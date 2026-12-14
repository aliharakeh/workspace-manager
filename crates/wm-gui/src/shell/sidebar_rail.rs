//! The sidebar folded to its icon rail (`<Sidebar collapsible="icon">`): the
//! app logo, one button per workspace (its logo or a folder in its color,
//! with a dot while one of its apps runs), and the theme and settings
//! buttons.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, InteractiveElement as _, IntoElement, ParentElement as _, StatefulInteractiveElement as _,
    Styled as _, div, px,
};

use super::status::workspace_logo;
use crate::panels::SettingsTab;
use crate::state::{DialogKind, ShellRequest, Stores};
use crate::ui::prelude::*;
use crate::ui::{Tone, theme, tooltip_text};

/// Width of the rail (`--sidebar-width-icon: 3rem`).
pub const WIDTH: f32 = 48.0;

pub fn render(stores: Stores, cx: &mut App) -> impl IntoElement {
    let theme = cx.theme().clone();
    let dark = theme.is_dark();
    let route = stores.route(cx);
    let list = stores.workspaces.read(cx).ordered();

    let mut rows = v_flex().gap_1().p_2().items_center();
    for ws in &list {
        let id = ws.id;
        let active = route.workspace_id == Some(id);
        let running = {
            let runner = stores.runner.read(cx);
            stores
                .apps
                .read(cx)
                .by_workspace
                .get(&id)
                .is_some_and(|apps| apps.iter().any(|a| runner.is_running(a.id)))
        };
        let s = stores.clone();
        let tint = ws
            .color
            .as_deref()
            .and_then(|c| theme::workspace_tint(c, if active { 22.0 } else { 11.0 }));
        let hover = theme.sidebar_accent;
        rows = rows.child(tooltip_text(
            div()
                .id(("rail-ws", id as usize))
                .relative()
                .size(px(32.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.))
                .cursor_pointer()
                .when_some(tint, |d, c| d.bg(c))
                .when(active && tint.is_none(), |d| d.bg(hover))
                .hover(move |d| d.bg(hover))
                .on_click(move |_, _, cx| s.go_workspace(id, cx))
                .child(workspace_logo(ws, 16.0, cx))
                .when(running, |d| {
                    d.child(
                        div()
                            .absolute()
                            .top(px(3.))
                            .right(px(3.))
                            .child(status_dot(Tone::Success).size(6.0)),
                    )
                }),
            ws.name.clone(),
        ));
    }

    let s_new = stores.clone();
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
                .h(px(48.))
                .items_center()
                .justify_center()
                .border_b_1()
                .border_color(theme.sidebar_border)
                .child(
                    div()
                        .size(px(28.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(8.))
                        .bg(theme.primary)
                        .text_color(theme.primary_foreground)
                        .child(Icon::new(IconName::AppWindow).size(px(16.))),
                ),
        )
        .child(
            div()
                .id("rail-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(rows),
        )
        .child(
            v_flex()
                .gap_1()
                .p_2()
                .items_center()
                .border_t_1()
                .border_color(theme.sidebar_border)
                .child(
                    Button::new("rail-new-workspace")
                        .ghost()
                        .small()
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
                )
                .child(
                    Button::new("rail-theme")
                        .ghost()
                        .small()
                        .icon(if dark { IconName::Sun } else { IconName::Moon })
                        .tooltip(if dark {
                            "Switch to light theme"
                        } else {
                            "Switch to dark theme"
                        })
                        .on_click(move |_, _, cx| s_theme.request(ShellRequest::ToggleTheme, cx)),
                )
                .child(
                    Button::new("rail-settings")
                        .ghost()
                        .small()
                        .icon(IconName::Settings)
                        .tooltip("Settings")
                        .on_click(move |_, _, cx| {
                            s_settings.request(ShellRequest::Settings(Some(SettingsTab::Ports)), cx)
                        }),
                ),
        )
}
