//! The sidebar (`app-sidebar.tsx`): workspaces (pinned first, then the saved
//! order), their apps with status dots and run buttons, drag to reorder,
//! pin/unpin, per-device collapse state, theme toggle and settings.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AppContext as _, Context, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px,
};
use wm_api::types::Workspace;

use super::status::{app_status_dot, workspace_logo};
use crate::panels::SettingsTab;
use crate::route::AppTab;
use crate::run_controls::{RunControls, RunVariant};
use crate::state::{DialogKind, RouteChanged, ShellRequest, Stores, array_move};
use crate::ui::prelude::*;
use crate::ui::{DropdownMenu as _, PopupMenuItem, Tone, theme};

/// Width of the sidebar (`--sidebar-width: 16rem`).
pub const WIDTH: f32 = 256.0;

/// What a dragged workspace row carries.
#[derive(Clone)]
struct DragWorkspace {
    id: i64,
    name: SharedString,
}

/// The floating label shown while dragging.
struct DragLabel(SharedString);

impl Render for DragLabel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_3()
            .py_1p5()
            .rounded(px(6.))
            .bg(cx.theme().sidebar_accent)
            .text_color(cx.theme().sidebar_accent_foreground)
            .border_1()
            .border_color(cx.theme().sidebar_border)
            .text_sm()
            .opacity(0.9)
            .child(self.0.clone())
    }
}

pub struct Sidebar {
    stores: Stores,
    _subs: Vec<Subscription>,
}

impl Sidebar {
    pub fn new(stores: Stores, cx: &mut Context<Self>) -> Self {
        let mut subs = vec![
            cx.observe(&stores.workspaces, |_, _, cx| cx.notify()),
            cx.observe(&stores.apps, |_, _, cx| cx.notify()),
            cx.observe(&stores.runner, |_, _, cx| cx.notify()),
            cx.observe(&stores.local, |_, _, cx| cx.notify()),
            cx.observe(&stores.nav, |_, _, cx| cx.notify()),
            // The shell renders this view cached: a theme change must repaint it
            // even when no store changed (system appearance switch).
            cx.observe_global::<gpui_component::Theme>(|_, cx| cx.notify()),
        ];
        // Opening a workspace (from the palette, a link or a click) expands it.
        let local = stores.local.clone();
        subs.push(
            cx.subscribe(&stores.nav, move |_, _, ev: &RouteChanged, cx| {
                if let Some(id) = ev.0.workspace_id
                    && local.read(cx).is_collapsed(id)
                {
                    local.update(cx, |l, cx| {
                        l.set_collapsed(id, false);
                        cx.notify();
                    });
                }
            }),
        );
        Self {
            stores,
            _subs: subs,
        }
    }

    fn toggle_collapsed(&self, id: i64, cx: &mut Context<Self>) {
        self.stores.local.update(cx, |l, cx| {
            let now = l.is_collapsed(id);
            l.set_collapsed(id, !now);
            cx.notify();
        });
    }

    /// Moves `dragged` onto the place of `target` and saves the order
    /// (`handleDragEnd` + `moveWorkspace`).
    fn move_workspace(&self, dragged: i64, target: i64, cx: &mut Context<Self>) {
        if dragged == target {
            return;
        }
        let mut ids: Vec<i64> = self
            .stores
            .workspaces
            .read(cx)
            .ordered()
            .iter()
            .map(|w| w.id)
            .collect();
        let (Some(from), Some(to)) = (
            ids.iter().position(|i| *i == dragged),
            ids.iter().position(|i| *i == target),
        ) else {
            return;
        };
        array_move(&mut ids, from, to);
        self.stores.reorder_workspaces(ids, cx);
    }

    fn workspace_row(
        &mut self,
        index: usize,
        count: usize,
        ws: &Workspace,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let stores = self.stores.clone();
        let theme = cx.theme().clone();
        let route = stores.route(cx);
        let id = ws.id;
        let expanded = !stores.local.read(cx).is_collapsed(id);
        // Only what the rows show, borrowed from the stores: no clone of the
        // apps or of every status per frame.
        let apps: Vec<(i64, SharedString, bool, gpui::AnyElement)> = {
            let r = stores.runner.read(cx);
            stores
                .apps
                .read(cx)
                .by_workspace
                .get(&id)
                .map(|list| {
                    list.iter()
                        .map(|a| {
                            let status = r.status.get(&a.id);
                            (
                                a.id,
                                SharedString::from(a.name.clone()),
                                status.is_some_and(|s| s.running),
                                app_status_dot(status).into_any_element(),
                            )
                        })
                        .collect()
                })
                .unwrap_or_default()
        };
        let running_here = {
            let r = stores.runner.read(cx);
            apps.iter().filter(|a| r.is_running(a.0)).count()
        };
        let is_active = route.workspace_id == Some(id) && route.app_id.is_none();
        let color = ws.color.clone();
        let tint = |p: f32| color.as_deref().and_then(|c| theme::workspace_tint(c, p));
        let line = color.as_deref().and_then(theme::workspace_color);
        let name: SharedString = ws.name.clone().into();
        let pinned = ws.pinned;

        let row_bg = tint(11.0);
        let row_hover = tint(16.0).unwrap_or(theme.sidebar_accent);
        let row_active = tint(22.0).unwrap_or(theme.sidebar_accent);

        let stores_click = stores.clone();
        let button =
            h_flex()
                .id(("ws-row", id as usize))
                .flex_1()
                .min_w_0()
                .h(px(32.))
                .gap_2()
                .px_2()
                .items_center()
                .rounded(px(6.))
                .text_sm()
                .cursor_pointer()
                .when_some(row_bg, |d, c| d.bg(c))
                .hover(move |d| d.bg(row_hover))
                .when(is_active, {
                    let fg = theme.sidebar_accent_foreground;
                    move |d| d.bg(row_active).font_medium().text_color(fg)
                })
                .on_click(move |_, _, cx| stores_click.go_workspace(id, cx))
                .on_drag(
                    DragWorkspace {
                        id,
                        name: name.clone(),
                    },
                    |d, _, _, cx| cx.new(|_| DragLabel(d.name.clone())),
                )
                .drag_over::<DragWorkspace>(|s, _, _, cx| s.bg(cx.theme().sidebar_accent))
                .on_drop(cx.listener(move |this, d: &DragWorkspace, _, cx| {
                    this.move_workspace(d.id, id, cx)
                }))
                .child(workspace_logo(ws, 16.0, cx))
                .child(div().flex_1().min_w_0().truncate().child(name.clone()))
                .when(pinned, |d| {
                    d.child(
                        Icon::new(IconName::Pin)
                            .size(px(10.))
                            .flex_shrink_0()
                            .text_color(theme.sidebar_foreground)
                            .opacity(0.6),
                    )
                })
                .when(running_here > 0, |d| {
                    d.child(
                        pill(format!("{running_here}"))
                            .tone(Tone::Success)
                            .with_dot(),
                    )
                });

        let toggle = Button::new(("ws-toggle", id as usize))
            .ghost()
            .xsmall()
            .icon(if expanded {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            })
            .tooltip(if expanded {
                format!("Collapse {}", ws.name)
            } else {
                format!("Expand {}", ws.name)
            })
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_collapsed(id, cx)));

        let menu_stores = stores.clone();
        let menu = Button::new(("ws-menu", id as usize))
            .ghost()
            .xsmall()
            .icon(IconName::Ellipsis)
            .tooltip("Workspace menu")
            .dropdown_menu(move |menu, _, _| {
                let dialog = |kind: DialogKind| {
                    let s = menu_stores.clone();
                    move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut gpui::App| {
                        s.request(
                            ShellRequest::Dialog {
                                kind,
                                workspace_id: Some(id),
                                app_id: None,
                            },
                            cx,
                        )
                    }
                };
                let s_pin = menu_stores.clone();
                let s_up = menu_stores.clone();
                let s_down = menu_stores.clone();
                let mut menu = menu
                    .item(PopupMenuItem::new("Add app").on_click(dialog(DialogKind::NewApp)))
                    .item(
                        PopupMenuItem::new("New app from blueprint")
                            .on_click(dialog(DialogKind::NewAppFromBlueprint)),
                    )
                    .item(
                        PopupMenuItem::new(if pinned { "Unpin" } else { "Pin to top" })
                            .icon(if pinned {
                                IconName::PinOff
                            } else {
                                IconName::Pin
                            })
                            .on_click(move |_, _, cx| s_pin.set_pinned(id, !pinned, cx)),
                    );
                if index > 0 {
                    menu = menu.item(
                        PopupMenuItem::new("Move up")
                            .icon(IconName::ArrowUp)
                            .on_click(move |_, _, cx| move_by(&s_up, id, -1, cx)),
                    );
                }
                if index + 1 < count {
                    menu = menu.item(
                        PopupMenuItem::new("Move down")
                            .icon(IconName::ArrowDown)
                            .on_click(move |_, _, cx| move_by(&s_down, id, 1, cx)),
                    );
                }
                menu.item(PopupMenuItem::new("Edit").on_click(dialog(DialogKind::EditWorkspace)))
                    .item(
                        PopupMenuItem::new("Export…").on_click(dialog(DialogKind::ExportWorkspace)),
                    )
                    .item(
                        PopupMenuItem::new("Delete").on_click(dialog(DialogKind::DeleteWorkspace)),
                    )
            });

        let mut item = v_flex()
            .id(("ws-item", id as usize))
            .w_full()
            .rounded(px(6.))
            .when_some(tint(5.0), |d, c| d.bg(c))
            .child(
                h_flex()
                    .items_center()
                    .gap_0p5()
                    .child(button)
                    .child(toggle)
                    .child(menu),
            );

        if expanded {
            let mut sub = v_flex()
                .ml_3p5()
                .pl_2p5()
                .py_0p5()
                .gap_0p5()
                .border_l_1()
                .border_color(line.unwrap_or(theme.sidebar_border))
                .when(line.is_some(), |d| d.border_l_2());
            if apps.is_empty() {
                let s = stores.clone();
                sub = sub.child(
                    h_flex()
                        .id(("ws-add", id as usize))
                        .h(px(28.))
                        .gap_2()
                        .px_2()
                        .items_center()
                        .rounded(px(6.))
                        .text_sm()
                        .text_color(theme.sidebar_foreground)
                        .cursor_pointer()
                        .hover(move |d| d.bg(row_hover))
                        .on_click(move |_, _, cx| {
                            s.request(
                                ShellRequest::Dialog {
                                    kind: DialogKind::NewApp,
                                    workspace_id: Some(id),
                                    app_id: None,
                                },
                                cx,
                            )
                        })
                        .child(Icon::new(IconName::Plus).size(px(14.)))
                        .child("Add app"),
                );
            }
            for (app_id, app_name, running, dot) in apps {
                let selected = route.app_id == Some(app_id);
                let s = stores.clone();
                sub = sub.child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .justify_between()
                        .gap_1()
                        .child(
                            h_flex()
                                .id(("app-row", app_id as usize))
                                .flex_1()
                                .min_w_0()
                                .h(px(28.))
                                .gap_2()
                                .px_2()
                                .items_center()
                                .rounded(px(6.))
                                .text_sm()
                                .cursor_pointer()
                                .hover(move |d| d.bg(row_hover))
                                .when(selected, {
                                    let fg = theme.sidebar_accent_foreground;
                                    move |d| d.bg(row_active).text_color(fg)
                                })
                                .on_click(move |_, _, cx| s.go_app(id, app_id, AppTab::Env, cx))
                                .child(dot)
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .when(running, |d| d.font_medium())
                                        .child(app_name),
                                ),
                        )
                        .child(
                            RunControls::new(format!("sb-run-{app_id}"), app_id)
                                .variant(RunVariant::Compact),
                        ),
                );
            }
            item = item.child(sub);
        }
        item
    }
}

/// A full-width sidebar button (`SidebarMenuButton`): icon and label, left
/// aligned.
fn menu_button(
    id: &'static str,
    icon: IconName,
    label: &'static str,
    tooltip: &'static str,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    tooltip_text(
        h_flex()
            .id(id)
            .h(px(32.))
            .w_full()
            .gap_2()
            .px_2()
            .items_center()
            .rounded(px(6.))
            .text_sm()
            .cursor_pointer()
            .hover(|d| d.bg(gpui::hsla(0., 0., 0.5, 0.12)))
            .on_click(on_click)
            .child(Icon::new(icon).size(px(16.)))
            .child(label),
        tooltip,
    )
}

/// Moves a workspace one place up or down (the menu's Move up / Move down).
fn move_by(stores: &Stores, id: i64, delta: isize, cx: &mut gpui::App) {
    let mut ids: Vec<i64> = stores
        .workspaces
        .read(cx)
        .ordered()
        .iter()
        .map(|w| w.id)
        .collect();
    let Some(from) = ids.iter().position(|i| *i == id) else {
        return;
    };
    let to = from as isize + delta;
    if to < 0 || to as usize >= ids.len() {
        return;
    }
    array_move(&mut ids, from, to as usize);
    stores.reorder_workspaces(ids, cx);
}

impl Render for Sidebar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let stores = self.stores.clone();
        if stores.local.read(cx).state.sidebar_collapsed {
            return super::sidebar_rail::render(stores, cx).into_any_element();
        }
        let theme = cx.theme().clone();
        let dark = theme.is_dark();
        let list = stores.workspaces.read(cx).ordered();
        let count = list.len();

        let mut rows = v_flex().gap_1().p_2();
        if list.is_empty() {
            rows = rows.child(
                h_flex()
                    .h(px(32.))
                    .gap_2()
                    .px_2()
                    .items_center()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(Icon::new(IconName::Folder).size(px(16.)))
                    .child("No workspaces yet"),
            );
        }
        for (i, ws) in list.iter().enumerate() {
            rows = rows.child(self.workspace_row(i, count, ws, cx));
        }

        let s_new = stores.clone();
        let s_import = stores.clone();
        let s_theme = stores.clone();
        let s_settings = stores.clone();

        v_flex()
            .w(px(WIDTH))
            .h_full()
            .flex_shrink_0()
            .bg(theme.sidebar)
            .text_color(theme.sidebar_foreground)
            .border_r_1()
            .border_color(theme.sidebar_border)
            .child(
                h_flex()
                    .gap_2()
                    .px_4()
                    .py_2()
                    .items_center()
                    .border_b_1()
                    .border_color(theme.sidebar_border)
                    .child(
                        div()
                            .size(px(28.))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(8.))
                            .bg(theme.primary)
                            .text_color(theme.primary_foreground)
                            .child(Icon::new(IconName::AppWindow).size(px(16.))),
                    )
                    .child(
                        v_flex()
                            .min_w_0()
                            .child(
                                div()
                                    .text_sm()
                                    .font_medium()
                                    .truncate()
                                    .child("Workspace Manager"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child("Local workspaces"),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .px_4()
                    .pt_2()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_xs()
                            .font_medium()
                            .text_color(theme.muted_foreground)
                            .child("Workspaces"),
                    )
                    .child(
                        h_flex()
                            .gap_0p5()
                            .child(
                                Button::new("import-workspace")
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::Upload)
                                    .tooltip("Import workspace…")
                                    .on_click(move |_, _, cx| {
                                        s_import.request(
                                            ShellRequest::Dialog {
                                                kind: DialogKind::ImportWorkspace,
                                                workspace_id: None,
                                                app_id: None,
                                            },
                                            cx,
                                        )
                                    }),
                            )
                            .child(
                                Button::new("new-workspace")
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::Plus)
                                    .tooltip("New workspace")
                                    .on_click(move |_, _, cx| {
                                        s_new.request(
                                            ShellRequest::Dialog {
                                                kind: DialogKind::NewWorkspace,
                                                workspace_id: None,
                                                app_id: None,
                                            },
                                            cx,
                                        )
                                    }),
                            ),
                    ),
            )
            .child(
                div()
                    .id("sidebar-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(rows),
            )
            .child(
                v_flex()
                    .gap_1()
                    .p_2()
                    .border_t_1()
                    .border_color(theme.sidebar_border)
                    .child(menu_button(
                        "theme-toggle",
                        if dark { IconName::Sun } else { IconName::Moon },
                        "Theme",
                        if dark {
                            "Switch to light theme"
                        } else {
                            "Switch to dark theme"
                        },
                        move |_, _, cx| s_theme.request(ShellRequest::ToggleTheme, cx),
                    ))
                    .child(menu_button(
                        "open-settings",
                        IconName::Settings,
                        "Settings",
                        "Settings",
                        move |_, _, cx| {
                            s_settings.request(ShellRequest::Settings(Some(SettingsTab::Ports)), cx)
                        },
                    )),
            )
            .into_any_element()
    }
}
