//! The workspace page (`workspace-detail.tsx`, `workspace-run-controls.tsx`,
//! `workspace-color-picker.tsx`): counts, start/stop all, color and logo, and
//! the grid of app cards with drag-to-reorder.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AppContext as _, Context, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px,
};
use wm_api::types::{self as t, App as AppRow, Workspace, WorkspaceRunResult};

use super::open_buttons::{OpenEditorButton, OpenFolderButton};
use super::status::{app_state_badge, workspace_logo};
use crate::app_state::{AppVisualState, ready_urls, visual_state_of};
use crate::panels::run::script_buttons::AppScriptButtonsView;
use crate::route::AppTab;
use crate::run_controls::{RunControls, RunVariant};
use crate::state::{DialogKind, ShellRequest, Stores, array_move};
use crate::ui::prelude::*;
use crate::ui::{Tone, Tooltip, theme};

/// Colors a workspace can be given, stored as "#rrggbb"
/// (`WORKSPACE_COLORS` in `lib/workspace-colors.ts`).
pub const WORKSPACE_COLORS: [(&str, &str); 9] = [
    ("Red", "#ef4444"),
    ("Orange", "#f97316"),
    ("Amber", "#f59e0b"),
    ("Green", "#22c55e"),
    ("Teal", "#14b8a6"),
    ("Blue", "#3b82f6"),
    ("Violet", "#8b5cf6"),
    ("Pink", "#ec4899"),
    ("Gray", "#64748b"),
];

/// Summarizes a workspace-wide start or stop for a toast
/// (`summarize` in `workspace-run-controls.tsx`): (title, errors, failed).
pub fn summarize_run(result: &WorkspaceRunResult, done: &str) -> (String, String, bool) {
    let count = |status: &str| result.results.iter().filter(|r| r.status == status).count();
    let errors: Vec<_> = result
        .results
        .iter()
        .filter(|r| r.status == "error")
        .collect();
    let mut parts = vec![format!("{} {done}", count(done))];
    if count("skipped") > 0 {
        parts.push(format!("{} skipped", count("skipped")));
    }
    if count("excluded") > 0 {
        parts.push(format!("{} excluded", count("excluded")));
    }
    if !errors.is_empty() {
        parts.push(format!("{} failed", errors.len()));
    }
    let detail = errors
        .iter()
        .map(|r| {
            format!(
                "{}: {}",
                r.name,
                if r.message.is_empty() {
                    "failed"
                } else {
                    &r.message
                }
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    (parts.join(", "), detail, !errors.is_empty())
}

/// What a dragged app card carries.
#[derive(Clone)]
struct DragApp {
    workspace_id: i64,
    id: i64,
    name: SharedString,
}

struct DragLabel(SharedString);

impl Render for DragLabel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_3()
            .py_1p5()
            .rounded(px(8.))
            .bg(cx.theme().popover)
            .text_color(cx.theme().popover_foreground)
            .border_1()
            .border_color(cx.theme().border)
            .text_sm()
            .opacity(0.9)
            .child(self.0.clone())
    }
}

pub struct WorkspaceDetail {
    stores: Stores,
    /// "start" or "stop" while a workspace-wide call is running.
    busy: Option<&'static str>,
    saving_color: bool,
    saving_logo: bool,
    /// "Start one after another" of the Options menu (not remembered, like
    /// the web app's component state).
    sequential: std::rc::Rc<std::cell::Cell<bool>>,
    _subs: Vec<Subscription>,
}

impl WorkspaceDetail {
    pub fn new(stores: Stores, cx: &mut Context<Self>) -> Self {
        let subs = vec![
            cx.observe(&stores.workspaces, |_, _, cx| cx.notify()),
            cx.observe(&stores.apps, |_, _, cx| cx.notify()),
            cx.observe(&stores.runner, |_, _, cx| cx.notify()),
            cx.observe(&stores.nav, |_, _, cx| cx.notify()),
        ];
        Self {
            stores,
            busy: None,
            saving_color: false,
            saving_logo: false,
            sequential: Default::default(),
            _subs: subs,
        }
    }

    fn run_all(&mut self, workspace_id: i64, start: bool, cx: &mut Context<Self>) {
        self.busy = Some(if start { "start" } else { "stop" });
        cx.notify();
        let stores = self.stores.clone();
        let sequential = self.sequential.get();
        cx.spawn(async move |this, cx| {
            let result = if start {
                stores
                    .api
                    .runner()
                    .start_workspace(workspace_id, &[], sequential)
                    .await
            } else {
                stores.api.runner().stop_workspace(workspace_id, &[]).await
            };
            cx.update(|cx| match result {
                Ok(r) => {
                    let (title, errors, failed) =
                        summarize_run(&r, if start { "started" } else { "stopped" });
                    if failed {
                        stores.toast_error(&format!("{title}\n{errors}"), "", cx);
                    } else {
                        stores.toast_success(title, cx);
                    }
                }
                Err(e) => stores.toast_error(
                    &e.message,
                    &format!(
                        "Failed to {} the workspace's apps",
                        if start { "start" } else { "stop" }
                    ),
                    cx,
                ),
            });
            let _ = this.update(cx, |s, cx| {
                s.busy = None;
                cx.notify();
            });
        })
        .detach();
    }

    fn set_color(&mut self, ws: &Workspace, color: Option<&str>, cx: &mut Context<Self>) {
        if ws.color.as_deref() == color {
            return;
        }
        self.saving_color = true;
        cx.notify();
        let stores = self.stores.clone();
        let id = ws.id;
        // An empty color clears it.
        let body = t::WorkspaceUpdateInput {
            color: Some(color.unwrap_or("").to_string()),
            ..Default::default()
        };
        cx.spawn(async move |this, cx| {
            let result = stores.api.workspaces().update(id, &body).await;
            cx.update(|cx| match result {
                Ok(w) => stores.workspaces.update(cx, |s, cx| s.upsert(w, cx)),
                Err(e) => stores.toast_error(&e.message, "Failed to save color", cx),
            });
            let _ = this.update(cx, |s, cx| {
                s.saving_color = false;
                cx.notify();
            });
        })
        .detach();
    }

    fn upload_logo(&mut self, ws_id: i64, cx: &mut Context<Self>) {
        self.saving_logo = true;
        cx.notify();
        let stores = self.stores.clone();
        cx.spawn(async move |this, cx| {
            let picked = crate::api::pick_logo(cx).await;
            let result = match picked {
                Ok(Some(data)) => {
                    let body = t::WorkspaceUpdateInput {
                        logo_data: Some(data),
                        ..Default::default()
                    };
                    Some(stores.api.workspaces().update(ws_id, &body).await)
                }
                Ok(None) => None,
                Err(e) => Some(Err(e)),
            };
            cx.update(|cx| match result {
                Some(Ok(w)) => stores.workspaces.update(cx, |s, cx| s.upsert(w, cx)),
                Some(Err(e)) => stores.toast_error(&e.message, "Failed to save logo", cx),
                None => {}
            });
            let _ = this.update(cx, |s, cx| {
                s.saving_logo = false;
                cx.notify();
            });
        })
        .detach();
    }

    fn move_app(&self, ws_id: i64, dragged: i64, target: i64, cx: &mut Context<Self>) {
        if dragged == target {
            return;
        }
        let mut ids: Vec<i64> = self
            .stores
            .apps
            .read(cx)
            .apps(ws_id)
            .iter()
            .map(|a| a.id)
            .collect();
        let (Some(from), Some(to)) = (
            ids.iter().position(|i| *i == dragged),
            ids.iter().position(|i| *i == target),
        ) else {
            return;
        };
        array_move(&mut ids, from, to);
        self.stores.reorder_apps(ws_id, ids, cx);
    }

    fn color_picker(
        &mut self,
        ws: &Workspace,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        let current = ws.color.clone();
        let ws = ws.clone();
        let mut row = h_flex().gap_1p5().items_center();
        if !compact {
            row = row.child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child("Color"),
            );
        }
        let none_selected = current.is_none();
        let ws_none = ws.clone();
        row = row.child(
            div()
                .id("ws-color-none")
                .size(px(16.))
                .rounded_full()
                .border_1()
                .border_color(if none_selected {
                    theme.foreground
                } else {
                    theme.border
                })
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| this.set_color(&ws_none, None, cx)))
                .child(
                    div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child("×"),
                ),
        );
        for (name, hex) in WORKSPACE_COLORS {
            let selected = current.as_deref() == Some(hex);
            let ws = ws.clone();
            let color = theme::workspace_color(hex);
            row = row.child(
                div()
                    .id(SharedString::from(format!("ws-color-{hex}")))
                    .size(px(16.))
                    .rounded_full()
                    .when_some(color, |d, c| d.bg(c))
                    .border_2()
                    .border_color(if selected {
                        theme.foreground
                    } else {
                        theme::transparent()
                    })
                    .cursor_pointer()
                    .tooltip(move |window, cx| Tooltip::new(name).build(window, cx))
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.set_color(&ws, Some(hex), cx)),
                    ),
            );
        }
        row
    }

    fn app_card(&mut self, ws_id: i64, app: &AppRow, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let stores = self.stores.clone();
        let app_id = app.id;
        let status = stores.runner.read(cx).status_of(app_id).cloned();
        let state = visual_state_of(status.as_ref());
        let urls = ready_urls(status.as_ref());
        let (ring, tint, width) = match state {
            AppVisualState::Running => (
                theme::workspace_color(theme::EMERALD_500),
                theme::workspace_tint(theme::EMERALD_500, 4.0),
                2,
            ),
            AppVisualState::Task => (
                theme::workspace_color(theme::AMBER_500),
                theme::workspace_tint(theme::AMBER_500, 4.0),
                2,
            ),
            AppVisualState::Failed => (
                theme::workspace_tint(theme::RED_500, 70.0),
                theme::workspace_tint(theme::RED_500, 4.0),
                2,
            ),
            AppVisualState::Idle => (None, None, 1),
        };
        let name: SharedString = app.name.clone().into();
        let s_open = stores.clone();
        let ws_id_drop = ws_id;
        let handle_name = name.clone();

        v_flex()
            .id(("app-card", app_id as usize))
            .min_w_0()
            .gap_3()
            .p_4()
            .rounded(px(12.))
            .bg(tint.unwrap_or(theme.background))
            .border_color(ring.unwrap_or(theme.border))
            .when(width == 2, |d| d.border_2())
            .when(width == 1, |d| d.border_1())
            .drag_over::<DragApp>(|s, _, _, cx| s.border_color(cx.theme().ring))
            .on_drop(cx.listener(move |this, d: &DragApp, _, cx| {
                if d.workspace_id == ws_id_drop {
                    this.move_app(ws_id_drop, d.id, app_id, cx);
                }
            }))
            .child(
                h_flex()
                    .items_start()
                    .gap_2()
                    .child(
                        v_flex()
                            .id(("app-open", app_id as usize))
                            .min_w_0()
                            .flex_1()
                            .gap_1()
                            .cursor_pointer()
                            .on_click(move |_, _, cx| s_open.go_app(ws_id, app_id, AppTab::Env, cx))
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_base()
                                            .font_semibold()
                                            .truncate()
                                            .child(name.clone()),
                                    )
                                    .child(app_state_badge(status.as_ref())),
                            )
                            .child(
                                div()
                                    .font_family(theme.mono_font_family.clone())
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .truncate()
                                    .child(SharedString::from(app.project_path.clone())),
                            )
                            .when_some(
                                status
                                    .as_ref()
                                    .map(|s| s.error.clone())
                                    .filter(|e| !e.is_empty()),
                                |d, e| {
                                    d.child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.danger)
                                            .child(SharedString::from(e)),
                                    )
                                },
                            ),
                    )
                    .child(
                        h_flex()
                            .flex_shrink_0()
                            .items_center()
                            .gap_1()
                            .child(OpenFolderButton::new(app_id).ghost())
                            .child(OpenEditorButton::new(app_id).ghost())
                            .child(
                                div()
                                    .id(("app-drag", app_id as usize))
                                    .size(px(28.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(6.))
                                    .cursor_grab()
                                    .text_color(theme.muted_foreground)
                                    .hover(|d| d.bg(theme.muted))
                                    .tooltip(|window, cx| {
                                        Tooltip::new("Drag to reorder").build(window, cx)
                                    })
                                    .on_drag(
                                        DragApp {
                                            workspace_id: ws_id,
                                            id: app_id,
                                            name: handle_name,
                                        },
                                        |d, _, _, cx| cx.new(|_| DragLabel(d.name.clone())),
                                    )
                                    .child(Icon::new(IconName::GripVertical).size(px(16.))),
                            ),
                    ),
            )
            .when(!urls.is_empty(), |d| {
                d.child(
                    h_flex()
                        .flex_wrap()
                        .gap_1p5()
                        .children(urls.iter().enumerate().map(|(i, url)| {
                            let u = url.clone();
                            Button::new(("card-url", app_id as usize * 100 + i))
                                .xsmall()
                                .icon(IconName::ExternalLink)
                                .label(SharedString::from(u.clone()))
                                .on_click(move |_, _, cx| cx.open_url(&u))
                        })),
                )
            })
            .child(
                h_flex()
                    .mt_auto()
                    .pt_3()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .border_t_1()
                    .border_color(theme.border)
                    .child(
                        crate::panels::config_sets::picker::ConfigSetPickerView::new(
                            stores.clone(),
                            app_id,
                        ),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1()
                            .child(AppScriptButtonsView::new(stores.clone(), app_id))
                            .child(
                                RunControls::new(format!("card-run-{app_id}"), app_id)
                                    .variant(RunVariant::Icon),
                            ),
                    ),
            )
    }
}

impl Render for WorkspaceDetail {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let stores = self.stores.clone();
        let theme = cx.theme().clone();
        let Some(ws) = stores
            .route(cx)
            .workspace_id
            .and_then(|id| stores.workspaces.read(cx).get(id).cloned())
        else {
            return div().into_any_element();
        };
        let ws_id = ws.id;
        let apps = stores.apps.read(cx).apps(ws_id);
        let has_logo = !ws.logo_path.is_empty();
        let statuses = stores.runner.read(cx).status.clone();
        let st = |a: &AppRow| statuses.get(&a.id);

        let s_app = stores.clone();
        let s_bp = stores.clone();
        let s_shared = stores.clone();
        let shared_button = Button::new("shared-config")
            .icon(IconName::Link2)
            .label("Shared config")
            .tooltip("Variables every app in this workspace can link to")
            .on_click(move |_, _, cx| {
                s_shared.request(
                    ShellRequest::Dialog {
                        kind: DialogKind::SharedConfig,
                        workspace_id: Some(ws_id),
                        app_id: None,
                    },
                    cx,
                )
            });
        let logo_button = Button::new("upload-logo")
            .ghost()
            .small()
            .icon(IconName::ImageUp)
            .label(if has_logo {
                "Change logo…"
            } else {
                "Upload logo…"
            })
            .disabled(self.saving_logo)
            .on_click(cx.listener(move |this, _, _, cx| this.upload_logo(ws_id, cx)));

        if apps.is_empty() {
            let s_app2 = s_app.clone();
            let media = if has_logo {
                workspace_logo(&ws, 48.0, cx)
            } else {
                Icon::new(IconName::AppWindow)
                    .size(px(28.))
                    .into_any_element()
            };
            return v_flex()
                .flex_1()
                .items_center()
                .justify_center()
                .p_6()
                .gap_4()
                .child(
                    v_flex()
                        .max_w(px(448.))
                        .w_full()
                        .gap_4()
                        .items_center()
                        .p_6()
                        .rounded(px(14.))
                        .border_1()
                        .border_dashed()
                        .border_color(theme.border)
                        .child(media)
                        .child(div().text_lg().font_medium().child(SharedString::from(ws.name.clone())))
                        .child(
                            div()
                                .text_sm()
                                .text_center()
                                .text_color(theme.muted_foreground)
                                .child("This workspace has no apps yet. Add one to configure env, templates, and run commands."),
                        )
                        .child(
                            h_flex()
                                .gap_2()
                                .child(
                                    Button::new("empty-add-app")
                                        .primary()
                                        .icon(IconName::Plus)
                                        .label("Add app")
                                        .on_click(move |_, _, cx| {
                                            s_app2.request(
                                                ShellRequest::Dialog {
                                                    kind: DialogKind::NewApp,
                                                    workspace_id: Some(ws_id),
                                                    app_id: None,
                                                },
                                                cx,
                                            )
                                        }),
                                )
                                .child(
                                    Button::new("empty-from-blueprint")
                                        .icon(IconName::LayoutTemplate)
                                        .label("From blueprint")
                                        .on_click(move |_, _, cx| {
                                            s_bp.request(
                                                ShellRequest::Dialog {
                                                    kind: DialogKind::NewAppFromBlueprint,
                                                    workspace_id: Some(ws_id),
                                                    app_id: None,
                                                },
                                                cx,
                                            )
                                        }),
                                ),
                        )
                        .child(shared_button)
                        .child(self.color_picker(&ws, false, cx))
                        .child(logo_button),
                )
                .into_any_element();
        }

        let count_kind = |kind: &str| {
            apps.iter()
                .filter(|a| st(a).is_some_and(|s| s.running && s.kind == kind))
                .count()
        };
        let building = count_kind("build");
        let setting_up = count_kind("setup");
        let running = apps
            .iter()
            .filter(|a| st(a).is_some_and(|s| s.running))
            .count();
        let running =
            running - building.min(running) - setting_up.min(running - building.min(running));
        let failed = apps
            .iter()
            .filter(|a| st(a).is_some_and(|s| !s.running && !s.error.is_empty()))
            .count();
        let any_running = apps.iter().any(|a| st(a).is_some_and(|s| s.running));
        let included = apps.iter().filter(|a| !a.exclude_from_start_all).count();

        let logo = if has_logo {
            workspace_logo(&ws, 32.0, cx)
        } else {
            Icon::new(IconName::Folder)
                .size(px(16.))
                .opacity(0.7)
                .into_any_element()
        };
        let logo_trigger = div()
            .id("ws-logo-button")
            .size(px(36.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(8.))
            .cursor_pointer()
            .hover(|d| d.bg(theme.muted))
            .when(!has_logo, |d| {
                d.border_1().border_dashed().border_color(theme.border)
            })
            .tooltip(move |window, cx| {
                Tooltip::new(if has_logo {
                    "Change logo (remove it in Edit)"
                } else {
                    "Upload logo"
                })
                .build(window, cx)
            })
            .on_click(cx.listener(move |this, _, _, cx| this.upload_logo(ws_id, cx)))
            .child(logo);

        let cards: Vec<_> = apps
            .iter()
            .map(|a| self.app_card(ws_id, a, cx).into_any_element())
            .collect();

        let busy = self.busy;
        v_flex()
            .size_full()
            .min_h_0()
            .gap_4()
            .p_6()
            .child(
                h_flex()
                    .items_start()
                    .justify_between()
                    .gap_4()
                    .child(
                        h_flex()
                            .min_w_0()
                            .items_center()
                            .gap_3()
                            .child(logo_trigger)
                            .child(
                                h_flex()
                                    .min_w_0()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_xl()
                                            .font_medium()
                                            .truncate()
                                            .child(SharedString::from(ws.name.clone())),
                                    )
                                    .child(pill(format!(
                                        "{} app{}",
                                        apps.len(),
                                        if apps.len() == 1 { "" } else { "s" }
                                    )))
                                    .child(if running > 0 {
                                        pill(format!("{running} running"))
                                            .tone(Tone::Success)
                                            .with_dot()
                                    } else {
                                        pill("0 running")
                                    })
                                    .when(building > 0, |d| {
                                        d.child(
                                            pill(format!("{building} building"))
                                                .tone(Tone::Warning),
                                        )
                                    })
                                    .when(setting_up > 0, |d| {
                                        d.child(
                                            pill(format!("{setting_up} setting up"))
                                                .tone(Tone::Warning),
                                        )
                                    })
                                    .when(failed > 0, |d| {
                                        d.child(pill(format!("{failed} failed")).tone(Tone::Danger))
                                    }),
                            ),
                    )
                    .child(
                        h_flex()
                            .flex_shrink_0()
                            .items_center()
                            .gap_2()
                            .pt_1p5()
                            .child(
                                Button::new("start-all")
                                    .small()
                                    .success()
                                    .icon(IconName::Play)
                                    .label(if busy == Some("start") {
                                        "Starting…"
                                    } else {
                                        "Start all"
                                    })
                                    .disabled(busy.is_some() || included == 0)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.run_all(ws_id, true, cx)
                                    })),
                            )
                            .child({
                                let b = Button::new("stop-all")
                                    .small()
                                    .icon(IconName::Square)
                                    .label(if busy == Some("stop") {
                                        "Stopping…"
                                    } else {
                                        "Stop all"
                                    })
                                    .disabled(busy.is_some() || !any_running);
                                // Red only while there is something to stop.
                                let b = if any_running { b.danger() } else { b.outline() };
                                b.on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.run_all(ws_id, false, cx)
                                    }),
                                )
                            })
                            .child(super::run_options::options_button(
                                self.stores.clone(),
                                apps.clone(),
                                self.sequential.clone(),
                            ))
                            .child(shared_button)
                            .child(self.color_picker(&ws, true, cx)),
                    ),
            )
            .child(
                div()
                    .id("ws-grid")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(div().mt_2().grid().grid_cols(2).gap_4().children(cards)),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use t::WorkspaceRunAppResult;

    fn r(name: &str, status: &str, message: &str) -> WorkspaceRunAppResult {
        WorkspaceRunAppResult {
            app_id: 1,
            name: name.into(),
            status: status.into(),
            message: message.into(),
        }
    }

    #[test]
    fn summary_counts_and_lists_failures() {
        let res = WorkspaceRunResult {
            workspace_id: 1,
            results: vec![
                r("a", "started", ""),
                r("b", "started", ""),
                r("c", "skipped", "running"),
                r("d", "excluded", ""),
                r("e", "error", "no run configuration"),
                r("f", "error", ""),
            ],
        };
        let (title, errors, failed) = summarize_run(&res, "started");
        assert_eq!(title, "2 started, 1 skipped, 1 excluded, 2 failed");
        assert_eq!(errors, "e: no run configuration\nf: failed");
        assert!(failed);
        let (title, _, failed) = summarize_run(&WorkspaceRunResult::default(), "stopped");
        assert_eq!(title, "0 stopped");
        assert!(!failed);
    }
}
