//! Settings tab: processes listening in the watched port range, with kill
//! (`ports-panel.tsx`).

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyView, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window, div, px,
};
use wm_api::types::ListeningProcess;

use super::{PanelCtx, PanelDef, Placement, SettingsTab};
use crate::state::Stores;
use crate::ui::confirm_with_details;
use crate::ui::prelude::*;

#[cfg(test)]
mod view_tests;

pub static PANEL: PanelDef = PanelDef {
    id: "ports",
    title: "Listening ports",
    icon: IconName::Network,
    placement: Placement::Settings(SettingsTab::Ports),
    build,
};

fn build(ctx: &PanelCtx, window: &mut Window, cx: &mut App) -> AnyView {
    let ctx = ctx.clone();
    cx.new(|cx| PortsPanel::new(ctx, window, cx)).into()
}

/// `matchesQuery`: name, port or pid contains the (trimmed) query.
pub fn matches_query(entry: &ListeningProcess, query: &str) -> bool {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return true;
    }
    entry.name.to_lowercase().contains(&q)
        || entry.port.to_string().contains(&q)
        || entry.pid.to_string().contains(&q)
}

struct PortsPanel {
    stores: Stores,
    processes: Vec<ListeningProcess>,
    range: (i64, i64),
    query: Entity<InputState>,
    loading: bool,
    killing: bool,
    _subs: Vec<Subscription>,
}

impl PortsPanel {
    fn new(ctx: PanelCtx, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query = text_input(window, cx, "Search name, port, or PID…", "");
        let subs = vec![
            cx.subscribe_in(&query, window, |_, _, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            }),
        ];
        let mut panel = Self {
            stores: ctx.stores,
            processes: Vec::new(),
            range: (1024, 49151),
            query,
            loading: false,
            killing: false,
            _subs: subs,
        };
        panel.load(cx);
        panel
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.loading = true;
        cx.notify();
        let api = self.stores.api.clone();
        cx.spawn(async move |this, cx| {
            let result = api.ports().list().await;
            let _ = this.update(cx, |this, cx| {
                this.loading = false;
                match result {
                    Ok(data) => {
                        this.processes = data.processes;
                        this.range = (data.min, data.max);
                    }
                    Err(e) => this
                        .stores
                        .toast_error(&e.message, "Failed to list ports", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn confirm_kill(
        &mut self,
        entry: ListeningProcess,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let this = cx.entity();
        let rows = vec![
            (
                SharedString::from("Process"),
                SharedString::from(entry.name.clone()),
                false,
            ),
            (
                SharedString::from("Port"),
                SharedString::from(entry.port.to_string()),
                true,
            ),
            (
                SharedString::from("PID"),
                SharedString::from(entry.pid.to_string()),
                true,
            ),
        ];
        confirm_with_details(
            window,
            cx,
            "Kill process?",
            "This force-kills the process and frees its listening ports. This cannot be undone.",
            rows,
            "Kill process",
            move |_, cx| {
                let entry = entry.clone();
                this.update(cx, |this, cx| this.kill(entry, cx));
            },
        );
    }

    fn kill(&mut self, entry: ListeningProcess, cx: &mut Context<Self>) {
        self.killing = true;
        cx.notify();
        let api = self.stores.api.clone();
        cx.spawn(async move |this, cx| {
            let result = api.ports().kill(entry.pid).await;
            let _ = this.update(cx, |this, cx| {
                this.killing = false;
                match result {
                    Ok(_) => {
                        this.stores.toast_success(
                            format!("Killed {} (pid {})", entry.name, entry.pid),
                            cx,
                        );
                        this.load(cx);
                    }
                    Err(e) => this
                        .stores
                        .toast_error(&e.message, "Failed to kill process", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for PortsPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let query = input_value(&self.query, cx);
        let q = query.trim().to_string();
        let filtered: Vec<ListeningProcess> = self
            .processes
            .iter()
            .filter(|e| matches_query(e, &q))
            .cloned()
            .collect();

        let header = h_flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                h_flex()
                    .gap_1()
                    .text_sm()
                    .font_medium()
                    .child("Listening ports")
                    .child(
                        div()
                            .font_normal()
                            .text_color(theme.muted_foreground)
                            .child(SharedString::from(format!(
                                "{}–{}",
                                self.range.0, self.range.1
                            ))),
                    ),
            )
            .child(pill(self.processes.len().to_string()));

        let toolbar = h_flex()
            .gap_2()
            .items_center()
            .child(
                div().flex_1().child(
                    Input::new(&self.query)
                        .prefix(Icon::new(IconName::Search).size(px(16.)))
                        .cleanable(true)
                        .aria_label("Search processes"),
                ),
            )
            .child(
                Button::new("ports-refresh")
                    .outline()
                    .icon(IconName::RefreshCw)
                    .label("Refresh")
                    .disabled(self.loading)
                    .on_click(cx.listener(|this, _, _, cx| this.load(cx))),
            );

        let body = if self.loading && self.processes.is_empty() {
            v_flex()
                .gap_2()
                .p_3()
                .children((0..3).map(|_| div().h(px(48.)).w_full().rounded(px(6.)).bg(theme.muted)))
                .into_any_element()
        } else if self.processes.is_empty() {
            div()
                .min_h(px(192.))
                .flex()
                .items_center()
                .justify_center()
                .child(empty_state(
                    Some(IconName::Skull),
                    "No listening processes",
                    Some("Nothing is listening in this port range right now."),
                    [],
                ))
                .into_any_element()
        } else if filtered.is_empty() {
            div()
                .min_h(px(192.))
                .flex()
                .items_center()
                .justify_center()
                .child(empty_state(
                    Some(IconName::Search),
                    "No matches",
                    Some(format!("Nothing matches “{q}”.")),
                    [],
                ))
                .into_any_element()
        } else {
            let last = filtered.len() - 1;
            v_flex()
                .children(filtered.into_iter().enumerate().map(|(ix, entry)| {
                    let kill_entry = entry.clone();
                    h_flex()
                        .id(("port-row", ix))
                        .items_center()
                        .gap_3()
                        .px_3()
                        .py_2p5()
                        .when(ix != last, |d| d.border_b_1().border_color(theme.border))
                        .child(
                            v_flex()
                                .min_w_0()
                                .flex_1()
                                .child(
                                    div()
                                        .truncate()
                                        .font_medium()
                                        .child(SharedString::from(entry.name.clone())),
                                )
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .font_family(theme.mono_font_family.clone())
                                        .child(SharedString::from(format!(":{}", entry.port)))
                                        .child("·")
                                        .child(SharedString::from(format!("pid {}", entry.pid))),
                                ),
                        )
                        .child(
                            Button::new(("port-kill", ix))
                                .danger()
                                .xsmall()
                                .icon(IconName::Skull)
                                .label("Kill")
                                .tooltip(SharedString::from(format!("Kill {}", entry.name)))
                                .disabled(self.killing || self.loading)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.confirm_kill(kill_entry.clone(), window, cx)
                                })),
                        )
                }))
                .into_any_element()
        };

        v_flex()
            .gap_4()
            .child(header)
            .child(toolbar)
            .child(
                div()
                    .id("ports-list")
                    .max_h(px(360.))
                    .overflow_y_scroll()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(theme.border)
                    .child(body),
            )
            .when(!self.processes.is_empty() && !q.is_empty(), |d| {
                d.child(div().text_xs().text_color(theme.muted_foreground).child(
                    SharedString::from(format!(
                            "Showing {} of {}",
                            self.processes
                                .iter()
                                .filter(|e| matches_query(e, &q))
                                .count(),
                            self.processes.len()
                        )),
                ))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, port: i64, pid: i64) -> ListeningProcess {
        ListeningProcess {
            name: name.into(),
            port,
            pid,
        }
    }

    #[test]
    fn query_matches_name_port_or_pid() {
        let e = entry("Node.exe", 5173, 4242);
        assert!(matches_query(&e, ""));
        assert!(matches_query(&e, "  "));
        assert!(matches_query(&e, "node"));
        assert!(matches_query(&e, " NODE "));
        assert!(matches_query(&e, "517"));
        assert!(matches_query(&e, "424"));
        assert!(!matches_query(&e, "vite"));
        assert!(!matches_query(&e, "9999"));
    }
}
