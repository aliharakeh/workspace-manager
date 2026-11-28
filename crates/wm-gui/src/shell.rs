//! The root view: workspace/app sidebar, run controls and the terminal pane,
//! driven by the daemon through [`Link`].
//!
//! State lives in this one entity plus one [`TerminalView`] entity per
//! (app, command). A pump task drains the link's event channel in batches (so
//! a flood of terminal chunks costs one render, not thousands) and maps events
//! to state changes, following the reload rules of `App.tsx`.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use futures::StreamExt;
use futures::channel::mpsc::UnboundedReceiver;
use gpui::{
    AppContext, ClickEvent, Context, Entity, FontWeight, InteractiveElement, IntoElement,
    ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::{ActiveTheme, Disableable, h_flex, v_flex};
use serde_json::json;
use wm_api::methods as m;
use wm_api::types::{App as AppRow, LogEvent, RunConfig, RunnerOutput, StatusEvent, Workspace};

use crate::link::{Link, LinkEvent, UiEvent};
use crate::terminal_view::{Palette, TerminalEvent, TerminalView};

struct WorkspaceNode {
    ws: Workspace,
    apps: Vec<AppRow>,
}

/// Counters for the `WM_GUI_BENCH` mode.
#[derive(Default)]
struct Bench {
    on: bool,
    first_log: Option<Instant>,
    last_log: Option<Instant>,
    log_bytes: u64,
    log_events: u64,
    frames: u64,
}

pub struct Shell {
    link: Link,
    workspaces: Vec<WorkspaceNode>,
    selected: Option<i64>,
    status: HashMap<i64, StatusEvent>,
    terminals: HashMap<(i64, i64), Entity<TerminalView>>,
    /// The command shown for each app.
    shown: HashMap<i64, i64>,
    connected: bool,
    error: Option<String>,
    started: Instant,
    first_frame_logged: bool,
    bench: Bench,
}

/// Pinned workspaces first, then the daemon's saved order (a stable sort).
pub fn order_workspaces(list: &mut [Workspace]) {
    list.sort_by_key(|w| !w.pinned);
}

impl Shell {
    pub fn new(
        link: Link,
        mut rx: UnboundedReceiver<LinkEvent>,
        started: Instant,
        cx: &mut Context<Self>,
    ) -> Self {
        let bench = Bench {
            on: std::env::var_os("WM_GUI_BENCH").is_some(),
            ..Default::default()
        };
        let on = bench.on;
        cx.spawn(async move |this, cx| {
            while let Some(first) = rx.next().await {
                let mut batch = vec![first];
                while let Ok(more) = rx.try_recv() {
                    batch.push(more);
                }
                if this.update(cx, |s, cx| s.apply(batch, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        if on {
            // Foreground-responsiveness probe: how late do 10 ms timers fire
            // while the terminal is flooded?
            cx.spawn(async move |this, cx| {
                let mut worst = Duration::ZERO;
                let mut since = Instant::now();
                loop {
                    let t = Instant::now();
                    cx.background_executor()
                        .timer(Duration::from_millis(10))
                        .await;
                    let late = t.elapsed().saturating_sub(Duration::from_millis(10));
                    worst = worst.max(late);
                    if since.elapsed() >= Duration::from_secs(1) {
                        let line = this
                            .update(cx, |s, _| {
                                let b = &mut s.bench;
                                let l = format!(
                                    "[bench] t={:?} frames/s={} worst_timer_lateness={:?} events={} bytes={}",
                                    s.started.elapsed(),
                                    b.frames,
                                    worst,
                                    b.log_events,
                                    b.log_bytes
                                );
                                b.frames = 0;
                                l
                            })
                            .ok();
                        match line {
                            Some(l) => eprintln!("{l}"),
                            None => break,
                        }
                        worst = Duration::ZERO;
                        since = Instant::now();
                    }
                }
            })
            .detach();
        }
        let mut shell = Self {
            link,
            workspaces: Vec::new(),
            selected: None,
            status: HashMap::new(),
            terminals: HashMap::new(),
            shown: HashMap::new(),
            connected: false,
            error: None,
            started,
            first_frame_logged: false,
            bench,
        };
        shell.reload(cx);
        shell
    }

    /// Maps a batch of link events to state changes.
    fn apply(&mut self, batch: Vec<LinkEvent>, cx: &mut Context<Self>) {
        let mut reload = false;
        for ev in batch {
            if self.bench.on {
                match &ev {
                    LinkEvent::Daemon(UiEvent::Log(_)) => {}
                    other => eprintln!("[bench] {:?} {:?}", self.started.elapsed(), other),
                }
            }
            match ev {
                LinkEvent::Connected => {
                    self.connected = true;
                    reload = true;
                    if let Some(id) = self.selected {
                        self.open_app(id, cx);
                    }
                }
                LinkEvent::Disconnected => self.connected = false,
                LinkEvent::Daemon(UiEvent::Log(l)) => self.on_log(l, cx),
                LinkEvent::Daemon(UiEvent::Status(s)) => self.on_status(s, cx),
                LinkEvent::Daemon(UiEvent::DataChanged(d)) => {
                    if d.entity == "app" || d.entity == "workspace" {
                        reload = true;
                    }
                }
                LinkEvent::Daemon(UiEvent::Other(_)) => {}
            }
        }
        if reload {
            self.reload(cx);
        }
        cx.notify();
    }

    fn on_log(&mut self, l: LogEvent, cx: &mut Context<Self>) {
        let Ok(bytes) = B64.decode(l.data.as_bytes()) else {
            return;
        };
        if self.bench.on {
            let now = Instant::now();
            self.bench.first_log.get_or_insert(now);
            self.bench.last_log = Some(now);
            self.bench.log_bytes += bytes.len() as u64;
            self.bench.log_events += 1;
        }
        self.shown.entry(l.app_id).or_insert(l.command_id);
        let key = (l.app_id, l.command_id);
        if let Some(t) = self.terminals.get(&key) {
            t.update(cx, |t, cx| t.apply_chunk(l.offset, &bytes, cx));
        } else if self.selected == Some(l.app_id) {
            // First output of a command we are looking at: create its pane
            // and join it to the stream from the catch-up.
            self.ensure_terminal(l.app_id, l.command_id, cx);
        }
    }

    fn on_status(&mut self, s: StatusEvent, cx: &mut Context<Self>) {
        let app = s.app_id;
        let new_session = self
            .status
            .get(&app)
            .is_none_or(|old| old.session_id != s.session_id)
            && !s.session_id.is_empty();
        let first_cmd = s.processes.first().map(|p| p.command_id);
        self.status.insert(app, s);
        if new_session {
            // A new session restarts every command's offsets.
            self.terminals.retain(|(a, _), _| *a != app);
            self.shown.remove(&app);
        }
        if let Some(c) = first_cmd {
            self.shown.entry(app).or_insert(c);
        }
        if new_session
            && self.selected == Some(app)
            && let Some(c) = first_cmd
        {
            self.ensure_terminal(app, c, cx);
        }
    }

    /// Loads workspaces and their apps.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let link = self.link.clone();
        cx.spawn(async move |this, cx| {
            let result: anyhow::Result<Vec<WorkspaceNode>> = async {
                let mut list: Vec<Workspace> = link.call(m::WORKSPACES_LIST, ()).await?;
                order_workspaces(&mut list);
                let mut nodes = Vec::new();
                for ws in list {
                    let apps: Vec<AppRow> = link
                        .call(m::APPS_LIST, json!({"workspaceID": ws.id}))
                        .await?;
                    nodes.push(WorkspaceNode { ws, apps });
                }
                Ok(nodes)
            }
            .await;
            let _ = this.update(cx, |s, cx| {
                match result {
                    Ok(nodes) => {
                        s.workspaces = nodes;
                        s.error = None;
                    }
                    Err(e) => s.error = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn select_app(&mut self, id: i64, cx: &mut Context<Self>) {
        self.selected = Some(id);
        self.open_app(id, cx);
        cx.notify();
    }

    /// Fetches the app's status and catches its terminals up.
    fn open_app(&mut self, id: i64, cx: &mut Context<Self>) {
        // Forget stale panes: the catch-up rebuilds them (also after a
        // reconnect, when chunks may have been missed).
        self.terminals.retain(|(a, _), _| *a != id);
        let link = self.link.clone();
        cx.spawn(async move |this, cx| {
            let st: anyhow::Result<StatusEvent> =
                link.call(m::RUNNER_STATUS, json!({"appID": id})).await;
            let _ = this.update(cx, |s, cx| match st {
                Ok(st) => {
                    let cmds: Vec<i64> = st.processes.iter().map(|p| p.command_id).collect();
                    s.status.insert(id, st);
                    if let Some(first) = cmds.first() {
                        s.shown.entry(id).or_insert(*first);
                    }
                    for c in cmds {
                        s.ensure_terminal(id, c, cx);
                    }
                    cx.notify();
                }
                Err(e) => {
                    s.error = Some(e.to_string());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Creates the pane of one command, wires its resize to the daemon and
    /// starts the catch-up fetch.
    fn ensure_terminal(&mut self, app: i64, cmd: i64, cx: &mut Context<Self>) {
        if self.terminals.contains_key(&(app, cmd)) {
            return;
        }
        let dark = cx.theme().is_dark();
        let view = cx.new(|cx| {
            TerminalView::new(
                if dark {
                    Palette::dark()
                } else {
                    Palette::light()
                },
                cx,
            )
        });
        view.update(cx, |t, _| t.state.loading = true);
        let link = self.link.clone();
        cx.subscribe(&view, move |_this, _view, ev: &TerminalEvent, cx| {
            let TerminalEvent::Resized { cols, rows } = *ev;
            let link = link.clone();
            cx.spawn(async move |_this, _cx| {
                let _: anyhow::Result<serde_json::Value> = link
                    .call(
                        m::RUNNER_RESIZE,
                        json!({"appID": app, "commandID": cmd, "cols": cols, "rows": rows}),
                    )
                    .await;
            })
            .detach();
        })
        .detach();
        self.terminals.insert((app, cmd), view.clone());

        let link = self.link.clone();
        cx.spawn(async move |_this, cx| {
            let out: anyhow::Result<RunnerOutput> = link
                .call(m::RUNNER_OUTPUT, json!({"appID": app, "commandID": cmd}))
                .await;
            let (bytes, end) = match out {
                Ok(o) => (B64.decode(o.data.as_bytes()).unwrap_or_default(), o.end),
                Err(_) => (Vec::new(), 0),
            };
            view.update(cx, |t, cx| t.apply_catch_up(&bytes, end, cx));
        })
        .detach();
    }

    /// Starts the app's first run configuration.
    fn start(&mut self, id: i64, cx: &mut Context<Self>) {
        let link = self.link.clone();
        cx.spawn(async move |this, cx| {
            let result: anyhow::Result<StatusEvent> = async {
                let configs: Vec<RunConfig> = link
                    .call(m::RUN_CONFIG_LIST, json!({"appID": id, "configSetID": 0}))
                    .await?;
                let first = configs
                    .iter()
                    .find(|c| !c.commands.is_empty())
                    .or(configs.first())
                    .ok_or_else(|| anyhow::anyhow!("this app has no run configuration"))?;
                link.call(
                    m::RUNNER_START,
                    json!({"appID": id, "configSetID": 0, "kind": first.kind}),
                )
                .await
            }
            .await;
            let _ = this.update(cx, |s, cx| {
                match result {
                    Ok(st) => {
                        s.error = None;
                        s.on_status(st, cx);
                    }
                    Err(e) => s.error = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn stop(&mut self, id: i64, cx: &mut Context<Self>) {
        let link = self.link.clone();
        cx.spawn(async move |this, cx| {
            let r: anyhow::Result<StatusEvent> =
                link.call(m::RUNNER_STOP, json!({"appID": id})).await;
            let _ = this.update(cx, |s, cx| {
                match r {
                    Ok(st) => s.on_status(st, cx),
                    Err(e) => s.error = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn selected_app(&self) -> Option<&AppRow> {
        let id = self.selected?;
        self.workspaces
            .iter()
            .flat_map(|w| w.apps.iter())
            .find(|a| a.id == id)
    }
}

impl Render for Shell {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.first_frame_logged {
            self.first_frame_logged = true;
            if self.bench.on {
                eprintln!("[bench] first frame at {:?}", self.started.elapsed());
            }
        }
        self.bench.frames += 1;
        let theme = cx.theme().clone();

        // Sidebar.
        let mut sidebar = v_flex()
            .id("sidebar")
            .w(px(260.))
            .h_full()
            .flex_shrink_0()
            .overflow_y_scroll()
            .bg(theme.sidebar)
            .text_color(theme.sidebar_foreground)
            .border_r_1()
            .border_color(theme.sidebar_border)
            .p_2()
            .gap_1();
        for node in &self.workspaces {
            let title = if node.ws.pinned {
                format!("\u{2605} {}", node.ws.name)
            } else {
                node.ws.name.clone()
            };
            sidebar = sidebar.child(
                div()
                    .px_2()
                    .pt_2()
                    .text_xs()
                    .font_weight(FontWeight::BOLD)
                    .text_color(theme.muted_foreground)
                    .child(SharedString::from(title.to_uppercase())),
            );
            for app in &node.apps {
                let id = app.id;
                let active = self.selected == Some(id);
                let running = self.status.get(&id).is_some_and(|s| s.running);
                let dot = if running {
                    theme.success
                } else {
                    theme.muted_foreground
                };
                sidebar =
                    sidebar.child(
                        h_flex()
                            .id(("app", id as usize))
                            .gap_2()
                            .items_center()
                            .px_2()
                            .py_1()
                            .rounded(px(6.))
                            .cursor_pointer()
                            .when(active, |d| {
                                d.bg(theme.sidebar_accent)
                                    .text_color(theme.sidebar_accent_foreground)
                            })
                            .hover(|d| d.bg(theme.sidebar_accent))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                                this.select_app(id, cx)
                            }))
                            .child(div().size(px(8.)).rounded_full().bg(dot))
                            .child(SharedString::from(app.name.clone())),
                    );
            }
        }
        if self.workspaces.is_empty() {
            let msg = if self.connected {
                "No workspaces yet"
            } else {
                "Connecting to the daemon..."
            };
            sidebar = sidebar.child(div().p_2().text_color(theme.muted_foreground).child(msg));
        }

        // Main pane.
        let mut main = v_flex().flex_1().min_w_0().h_full();
        if let Some(app) = self.selected_app() {
            let id = app.id;
            let running = self.status.get(&id).is_some_and(|s| s.running);
            let label = self
                .status
                .get(&id)
                .map(|s| {
                    if s.running {
                        format!("running ({})", s.config_name)
                    } else {
                        "stopped".to_string()
                    }
                })
                .unwrap_or_else(|| "stopped".into());
            let header = h_flex()
                .gap_3()
                .items_center()
                .p_3()
                .border_b_1()
                .border_color(theme.border)
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .text_lg()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(SharedString::from(app.name.clone())),
                        )
                        .child(div().text_xs().text_color(theme.muted_foreground).child(
                            SharedString::from(format!("{}  -  {}", app.project_path, label)),
                        )),
                )
                .child(
                    Button::new("start")
                        .primary()
                        .label("Start")
                        .disabled(running)
                        .on_click(
                            cx.listener(move |this, _: &ClickEvent, _w, cx| this.start(id, cx)),
                        ),
                )
                .child(
                    Button::new("stop")
                        .label("Stop")
                        .disabled(!running)
                        .on_click(
                            cx.listener(move |this, _: &ClickEvent, _w, cx| this.stop(id, cx)),
                        ),
                );
            main = main.child(header);

            // Command tabs when a run has several commands.
            if let Some(st) = self.status.get(&id).filter(|s| s.processes.len() > 1) {
                let shown = self.shown.get(&id).copied();
                let mut tabs = h_flex().gap_1().px_3().py_1();
                for p in &st.processes {
                    let cmd = p.command_id;
                    let name = if p.label.is_empty() {
                        p.command.clone()
                    } else {
                        p.label.clone()
                    };
                    tabs = tabs.child(
                        Button::new(("tab", cmd as usize))
                            .label(SharedString::from(name))
                            .compact()
                            .when(shown == Some(cmd), |b| b.primary())
                            .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                                this.shown.insert(id, cmd);
                                cx.notify();
                            })),
                    );
                }
                main = main.child(tabs);
            }
            if let Some(e) = &self.error {
                main = main.child(
                    div()
                        .px_3()
                        .py_1()
                        .text_sm()
                        .text_color(theme.danger)
                        .child(SharedString::from(e.clone())),
                );
            }
            let term = self
                .shown
                .get(&id)
                .and_then(|c| self.terminals.get(&(id, *c)))
                .cloned();
            let pane = div().flex_1().min_h_0().p_2();
            main = main.child(match term {
                Some(t) => pane.child(t),
                None => pane.child(
                    div()
                        .text_color(theme.muted_foreground)
                        .child("No output yet. Press Start."),
                ),
            });
        } else {
            main = main.child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(theme.muted_foreground)
                    .child("Select an app"),
            );
            if let Some(e) = &self.error {
                main = main.child(
                    div()
                        .p_3()
                        .text_color(theme.danger)
                        .child(SharedString::from(e.clone())),
                );
            }
        }

        h_flex()
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(sidebar)
            .child(main)
    }
}

use gpui::prelude::FluentBuilder as _;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pinned_first_keeping_saved_order() {
        let mk = |id, pinned| Workspace {
            id,
            pinned,
            ..Default::default()
        };
        let mut v = vec![mk(1, false), mk(2, true), mk(3, false), mk(4, true)];
        order_workspaces(&mut v);
        let ids: Vec<i64> = v.iter().map(|w| w.id).collect();
        assert_eq!(ids, vec![2, 4, 1, 3]);
    }
}
