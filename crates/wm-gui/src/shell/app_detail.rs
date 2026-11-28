//! The app page (`app-detail.tsx`): name and state, config set strip, ready
//! URLs, actions, and the tab strip hosting the registered panels.

use std::collections::HashMap;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyView, Context, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px,
};

use super::open_buttons::{OpenEditorButton, OpenFolderButton};
use super::status::app_state_badge;
use crate::panels::run::script_buttons::AppScriptButtonsView;
use crate::panels::{self, PanelCtx, PanelDef, Placement};
use crate::route::AppTab;
use crate::run_controls::{RunControls, RunVariant};
use crate::state::{DialogKind, ShellRequest, Stores};
use crate::ui::prelude::*;

pub struct AppDetail {
    stores: Stores,
    workspace_id: i64,
    app_id: i64,
    /// Panels are built when first shown and kept while this app is open.
    built: HashMap<&'static str, AnyView>,
    /// The active config set the built panels belong to; they are rebuilt
    /// when it changes (React keys them on it).
    config_set: Option<Option<i64>>,
    _subs: Vec<Subscription>,
}

impl AppDetail {
    pub fn new(stores: Stores, workspace_id: i64, app_id: i64, cx: &mut Context<Self>) -> Self {
        let subs = vec![
            cx.observe(&stores.apps, |_, _, cx| cx.notify()),
            cx.observe(&stores.runner, |_, _, cx| cx.notify()),
            cx.observe(&stores.nav, |_, _, cx| cx.notify()),
        ];
        Self {
            stores,
            workspace_id,
            app_id,
            built: HashMap::new(),
            config_set: None,
            _subs: subs,
        }
    }

    fn panel_view(
        &mut self,
        def: &'static PanelDef,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyView {
        if let Some(v) = self.built.get(def.id) {
            return v.clone();
        }
        let ctx = PanelCtx {
            stores: self.stores.clone(),
            workspace_id: Some(self.workspace_id),
            app_id: Some(self.app_id),
        };
        let view = (def.build)(&ctx, window, cx);
        self.built.insert(def.id, view.clone());
        view
    }
}

impl Render for AppDetail {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let stores = self.stores.clone();
        let theme = cx.theme().clone();
        let Some(app) = stores
            .apps
            .read(cx)
            .find_in(self.workspace_id, self.app_id)
            .cloned()
        else {
            return div().into_any_element();
        };
        let app_id = app.id;
        if self.config_set != Some(app.active_config_set_id) {
            self.config_set = Some(app.active_config_set_id);
            self.built.clear();
        }
        let status = stores.runner.read(cx).status_of(app_id).cloned();
        let tab = stores.route(cx).tab_or_default();
        let urls = crate::app_state::ready_urls(status.as_ref());

        let header_panel =
            panels::find(Placement::AppHeader).map(|d| self.panel_view(d, window, cx));
        let tab_def = panels::for_tab(tab);
        let body = tab_def.map(|d| self.panel_view(d, window, cx));

        let labels: Vec<SharedString> = AppTab::ALL
            .iter()
            .map(|t| {
                panels::for_tab(*t)
                    .map(|d| d.title)
                    .unwrap_or_else(|| t.as_str())
                    .into()
            })
            .collect();
        let selected = AppTab::ALL.iter().position(|t| *t == tab).unwrap_or(0);

        let s_edit = stores.clone();
        let s_delete = stores.clone();
        let s_tab = stores.clone();
        let ws_id = self.workspace_id;

        v_flex()
            .size_full()
            .min_h_0()
            .gap_4()
            .p_6()
            .child(
                h_flex()
                    .items_start()
                    .justify_between()
                    .gap_3()
                    .child(
                        v_flex()
                            .min_w_0()
                            .gap_1()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_xl()
                                            .font_medium()
                                            .truncate()
                                            .child(SharedString::from(app.name.clone())),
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
                                    .filter(|s| s.running && !s.worktree.is_empty())
                                    .map(|s| s.worktree.clone()),
                                |d, wt| {
                                    d.child(
                                        h_flex()
                                            .gap_1()
                                            .items_center()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child(Icon::new(IconName::GitBranch).size(px(14.)))
                                            .child("In worktree")
                                            .child(
                                                div()
                                                    .font_family(theme.mono_font_family.clone())
                                                    .truncate()
                                                    .child(SharedString::from(wt)),
                                            ),
                                    )
                                },
                            )
                            .when_some(header_panel, |d, v| d.child(div().mt_2().child(v)))
                            .when(!urls.is_empty(), |d| {
                                d.child(h_flex().mt_2().flex_wrap().gap_2().children(
                                    urls.iter().enumerate().map(|(i, url)| {
                                        let u = url.clone();
                                        Button::new(("app-url", i))
                                            .small()
                                            .outline()
                                            .icon(IconName::ExternalLink)
                                            .label(SharedString::from(u.clone()))
                                            .tooltip(SharedString::from(u.clone()))
                                            .on_click(move |_, _, cx| cx.open_url(&u))
                                    }),
                                ))
                            })
                            .when_some(
                                status
                                    .as_ref()
                                    .map(|s| s.error.clone())
                                    .filter(|e| !e.is_empty()),
                                |d, e| {
                                    d.child(
                                        div()
                                            .mt_1()
                                            .text_sm()
                                            .text_color(theme.danger)
                                            .child(SharedString::from(e)),
                                    )
                                },
                            ),
                    )
                    .child(
                        h_flex()
                            .flex_shrink_0()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(AppScriptButtonsView::new(stores.clone(), app_id))
                            .when(tab != AppTab::Run, |d| {
                                d.child(
                                    RunControls::new("app-run", app_id)
                                        .variant(RunVariant::Icon)
                                        .go_logs(),
                                )
                            })
                            .child(div().w(px(1.)).h(px(32.)).bg(theme.border))
                            .child(OpenFolderButton::new(app_id))
                            .child(OpenEditorButton::new(app_id))
                            .child(
                                Button::new("edit-app")
                                    .small()
                                    .icon(IconName::Pencil)
                                    .tooltip("Edit the app's name and project path")
                                    .on_click(move |_, _, cx| {
                                        s_edit.request(
                                            ShellRequest::Dialog {
                                                kind: DialogKind::EditApp,
                                                workspace_id: Some(ws_id),
                                                app_id: Some(app_id),
                                            },
                                            cx,
                                        )
                                    }),
                            )
                            .child(
                                Button::new("delete-app")
                                    .small()
                                    .icon(IconName::Trash)
                                    .tooltip("Delete this app")
                                    .on_click(move |_, _, cx| {
                                        s_delete.request(
                                            ShellRequest::Dialog {
                                                kind: DialogKind::DeleteApp,
                                                workspace_id: Some(ws_id),
                                                app_id: Some(app_id),
                                            },
                                            cx,
                                        )
                                    }),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .child(tab_strip("app-tabs", labels, selected, move |ix, _, cx| {
                        s_tab.go_tab(AppTab::ALL[ix], cx)
                    })),
            )
            .child(
                div()
                    .id("app-panel")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(body),
            )
            .into_any_element()
    }
}
