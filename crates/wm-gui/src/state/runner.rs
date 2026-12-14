//! `RunnerStore`: run status per app (`use-app-statuses`, `use-runner-status`),
//! the terminals of the open app (`logs-panel.tsx`) and the run
//! configurations (`use-run-configs.ts`).

use std::collections::{HashMap, HashSet};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use gpui::{AppContext as _, Context, Entity, EventEmitter, Task};
use gpui_component::ActiveTheme as _;
use wm_api::types::{LogEvent, RunConfig, StatusEvent};

use crate::api::Api;
use crate::local::LocalStore;
use crate::state::Notices;
use crate::terminal_view::{TerminalEvent, TerminalView};
use crate::ui::theme::terminal_palette;

/// Run, stop or restart (`AppRunControls`'s three actions).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunAction {
    Start,
    Stop,
    Reload,
}

/// Emitted when an app's status changes.
#[derive(Debug, Clone, PartialEq)]
pub struct StatusChanged {
    pub app_id: i64,
}

impl EventEmitter<StatusChanged> for RunnerStore {}

/// The run configurations of one app (the active config set's).
#[derive(Debug, Clone, Default)]
pub struct RunConfigs {
    pub configs: Vec<RunConfig>,
    pub error: Option<String>,
    pub loaded: bool,
}

/// The configuration a run starts: the chosen key, else `dev`, else the first
/// (`useRunConfigs`'s `selected`).
pub fn choose_run_config<'a>(configs: &'a [RunConfig], key: Option<&str>) -> Option<&'a RunConfig> {
    key.and_then(|k| configs.iter().find(|c| c.kind == k))
        .or_else(|| configs.iter().find(|c| c.kind == "dev"))
        .or_else(|| configs.first())
}

/// Whether two statuses say the same thing. `ts` is left out: the daemon
/// stamps it with the time of every status call, so a poll would otherwise
/// always look like a change (and redraw).
pub fn same_status(a: &StatusEvent, b: &StatusEvent) -> bool {
    if a.ts == b.ts {
        return a == b;
    }
    let mut b = b.clone();
    b.ts = a.ts;
    *a == b
}

/// [`same_status`] over a whole status map.
pub fn same_statuses(a: &HashMap<i64, StatusEvent>, b: &HashMap<i64, StatusEvent>) -> bool {
    a.len() == b.len()
        && a.iter()
            .all(|(k, v)| b.get(k).is_some_and(|w| same_status(v, w)))
}

pub struct RunnerStore {
    api: Api,
    notices: Entity<Notices>,
    local: Entity<LocalStore>,
    /// The latest status of every app (`statusByAppId`).
    pub status: HashMap<i64, StatusEvent>,
    /// The open app (the route's), whose terminals are kept up to date.
    selected: Option<i64>,
    /// One pane per (app, command) of the open app's current run.
    pub terminals: HashMap<(i64, i64), Entity<TerminalView>>,
    /// The command shown for each app.
    pub shown: HashMap<i64, i64>,
    /// Apps with a start/stop/restart in flight.
    pub busy: HashSet<i64>,
    pub run_configs: HashMap<i64, RunConfigs>,
    /// Bumped by each status event of an app, so a slow status fetch does not
    /// overwrite a newer event (`gotEvent` in `useRunnerStatus`).
    status_gen: HashMap<i64, u64>,
}

impl RunnerStore {
    pub fn new(api: Api, notices: Entity<Notices>, local: Entity<LocalStore>) -> Self {
        Self {
            api,
            notices,
            local,
            status: HashMap::new(),
            selected: None,
            terminals: HashMap::new(),
            shown: HashMap::new(),
            busy: HashSet::new(),
            run_configs: HashMap::new(),
            status_gen: HashMap::new(),
        }
    }

    pub fn status_of(&self, app_id: i64) -> Option<&StatusEvent> {
        self.status.get(&app_id)
    }

    pub fn is_running(&self, app_id: i64) -> bool {
        self.status.get(&app_id).is_some_and(|s| s.running)
    }

    pub fn selected(&self) -> Option<i64> {
        self.selected
    }

    /// The terminal currently shown for an app.
    pub fn shown_terminal(&self, app_id: i64) -> Option<Entity<TerminalView>> {
        let cmd = self.shown.get(&app_id)?;
        self.terminals.get(&(app_id, *cmd)).cloned()
    }

    // ------------------------------------------------------------ events

    /// A pushed `runnerEvent` of type `log`.
    pub fn on_log(&mut self, l: LogEvent, cx: &mut Context<Self>) {
        self.shown.entry(l.app_id).or_insert(l.command_id);
        let key = (l.app_id, l.command_id);
        if let Some(t) = self.terminals.get(&key) {
            // Only decode output a pane will show.
            let Ok(bytes) = B64.decode(l.data.as_bytes()) else {
                return;
            };
            t.update(cx, |t, cx| t.apply_chunk(l.offset, &bytes, cx));
        } else if self.selected == Some(l.app_id) {
            // First output of a command we are looking at: create its pane
            // and join it to the stream from the catch-up.
            self.ensure_terminal(l.app_id, l.command_id, cx);
        }
    }

    /// A pushed `runnerEvent` of type `status`, or the result of a run call.
    pub fn on_status(&mut self, s: StatusEvent, cx: &mut Context<Self>) {
        let app = s.app_id;
        *self.status_gen.entry(app).or_default() += 1;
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
        cx.emit(StatusChanged { app_id: app });
        cx.notify();
    }

    /// `use-app-statuses`'s `refresh`: the statuses of every workspace's apps,
    /// replacing what was known. Transient failures keep the last known.
    pub fn refresh_statuses(&mut self, workspace_ids: Vec<i64>, cx: &mut Context<Self>) {
        if workspace_ids.is_empty() {
            if !self.status.is_empty() {
                self.status.clear();
                cx.notify();
            }
            return;
        }
        let api = self.api.clone();
        // Events that arrive during the fetch are newer than its answer.
        let gens = self.status_gen.clone();
        cx.spawn(async move |this, cx| {
            let fetched = futures::future::join_all(workspace_ids.into_iter().map(|id| {
                let api = api.clone();
                async move { api.runner().workspace_status(id).await }
            }))
            .await;
            let mut all = Vec::new();
            for r in fetched {
                match r {
                    Ok(v) => all.extend(v),
                    Err(_) => return,
                }
            }
            let _ = this.update(cx, |s, cx| {
                let mut next: HashMap<i64, StatusEvent> =
                    all.into_iter().map(|st| (st.app_id, st)).collect();
                for (app, g) in &s.status_gen {
                    if gens.get(app) != Some(g) {
                        match s.status.get(app) {
                            Some(cur) => next.insert(*app, cur.clone()),
                            None => next.remove(app),
                        };
                    }
                }
                // A session the events did not announce: its panes' offsets
                // are stale.
                let stale: Vec<i64> = next
                    .iter()
                    .filter(|(app, st)| {
                        s.status
                            .get(app)
                            .is_some_and(|old| old.session_id != st.session_id)
                    })
                    .map(|(app, _)| *app)
                    .collect();
                for app in &stale {
                    s.terminals.retain(|(a, _), _| a != app);
                    s.shown.remove(app);
                }
                if !same_statuses(&next, &s.status) {
                    s.status = next;
                    cx.notify();
                }
                if let Some(app) = s.selected.filter(|a| stale.contains(a)) {
                    let cmds: Vec<i64> = s.status[&app]
                        .processes
                        .iter()
                        .map(|p| p.command_id)
                        .collect();
                    if let Some(first) = cmds.first() {
                        s.shown.insert(app, *first);
                    }
                    for c in cmds {
                        s.ensure_terminal(app, c, cx);
                    }
                }
            });
        })
        .detach();
    }

    // ----------------------------------------------------------- open app

    /// Makes `app` the open app (or none). Its status is fetched and its
    /// terminals caught up.
    pub fn select(&mut self, app: Option<i64>, cx: &mut Context<Self>) {
        if self.selected == app {
            return;
        }
        self.selected = app;
        if let Some(id) = app {
            // Terminals kept from an earlier visit stayed current through the
            // log events (`on_log` feeds every existing pane), so they are
            // kept; only missing panes are created and caught up.
            self.fetch_open_app(id, cx);
        }
    }

    /// After a reconnect: chunks may have been missed, so every pane is
    /// dropped and the open app's are rebuilt from the catch-up.
    pub fn open_app(&mut self, id: i64, cx: &mut Context<Self>) {
        self.terminals.clear();
        self.fetch_open_app(id, cx);
    }

    /// Fetches the app's status and creates the panes it lacks.
    fn fetch_open_app(&mut self, id: i64, cx: &mut Context<Self>) {
        let generation = self.status_gen.get(&id).copied().unwrap_or(0);
        let api = self.api.clone();
        cx.spawn(async move |this, cx| {
            let st = api.runner().status(id).await;
            let _ = this.update(cx, |s, cx| {
                if s.status_gen.get(&id).copied().unwrap_or(0) != generation {
                    // An event arrived meanwhile and is newer.
                    return;
                }
                let cmds: Vec<i64> = st.processes.iter().map(|p| p.command_id).collect();
                let other_session = s
                    .status
                    .get(&id)
                    .is_some_and(|old| old.session_id != st.session_id);
                if other_session {
                    // Kept panes belong to an older session: their offsets
                    // do not match the new one.
                    s.terminals.retain(|(a, _), _| *a != id);
                    s.shown.remove(&id);
                }
                s.status.insert(id, st);
                if let Some(first) = cmds.first() {
                    s.shown.entry(id).or_insert(*first);
                }
                if s.selected == Some(id) {
                    for c in cmds {
                        s.ensure_terminal(id, c, cx);
                    }
                }
                cx.emit(StatusChanged { app_id: id });
                cx.notify();
            });
        })
        .detach();
    }

    /// Shows `cmd`'s output for the app (a click on a process tab), creating
    /// its terminal if it does not exist yet.
    pub fn show_command(&mut self, app: i64, cmd: i64, cx: &mut Context<Self>) {
        self.shown.insert(app, cmd);
        self.ensure_terminal(app, cmd, cx);
        cx.notify();
    }

    /// Creates the pane of one command, wires its resize to the daemon and
    /// starts the catch-up fetch.
    fn ensure_terminal(&mut self, app: i64, cmd: i64, cx: &mut Context<Self>) {
        if self.terminals.contains_key(&(app, cmd)) {
            return;
        }
        let dark = cx.theme().is_dark();
        let view = cx.new(|cx| TerminalView::new(terminal_palette(dark), cx));
        view.update(cx, |t, _| t.state.loading = true);
        let api = self.api.clone();
        cx.subscribe(&view, move |_this, _view, ev: &TerminalEvent, cx| {
            let TerminalEvent::Resized { cols, rows } = *ev;
            let api = api.clone();
            cx.spawn(async move |_this, _cx| {
                api.runner().resize(app, cmd, cols, rows).await;
            })
            .detach();
        })
        .detach();
        self.terminals.insert((app, cmd), view.clone());

        let api = self.api.clone();
        cx.spawn(async move |_this, cx| {
            let out = api.runner().output(app, cmd).await;
            // Up to a few MB: decode off the UI thread.
            let data = out.data;
            let bytes = cx
                .background_executor()
                .spawn(async move { B64.decode(data.as_bytes()).unwrap_or_default() })
                .await;
            view.update(cx, |t, cx| t.apply_catch_up(&bytes, out.end, cx));
        })
        .detach();
    }

    /// Re-themes every terminal (after a light/dark switch).
    pub fn apply_theme(&mut self, cx: &mut Context<Self>) {
        let dark = cx.theme().is_dark();
        for t in self.terminals.values() {
            t.update(cx, |t, cx| {
                t.palette = terminal_palette(dark);
                cx.notify();
            });
        }
    }

    // ------------------------------------------------------------ actions

    /// Runs `action` for an app. The task yields the new status on success;
    /// a failure becomes an error toast (`Runner action failed`).
    pub fn run_action(
        &mut self,
        app_id: i64,
        action: RunAction,
        cx: &mut Context<Self>,
    ) -> Task<Option<StatusEvent>> {
        if !self.busy.insert(app_id) {
            return Task::ready(None);
        }
        cx.notify();
        let api = self.api.clone();
        let kind = match action {
            RunAction::Start => self.selected_run_config(app_id, cx).map(|c| c.kind),
            _ => None,
        };
        cx.spawn(async move |this, cx| {
            let result = match action {
                RunAction::Start => match kind {
                    Some(kind) => api.runner().start(app_id, &kind, 0).await,
                    None => Err(crate::api::ApiError::new(
                        wm_api::Kind::Invalid,
                        "Add a run configuration first",
                    )),
                },
                RunAction::Stop => api.runner().stop(app_id).await,
                RunAction::Reload => api.runner().reload(app_id).await,
            };
            this.update(cx, |s, cx| {
                s.busy.remove(&app_id);
                match result {
                    Ok(st) => {
                        s.on_status(st.clone(), cx);
                        Some(st)
                    }
                    Err(e) => {
                        let msg = if e.message.is_empty() {
                            "Runner action failed".to_string()
                        } else {
                            e.message
                        };
                        s.notices.update(cx, |n, cx| n.error(msg, cx));
                        cx.notify();
                        None
                    }
                }
            })
            .ok()
            .flatten()
        })
    }

    // ------------------------------------------------------- run configs

    /// The run configuration a start would use, once the list is loaded.
    pub fn selected_run_config(&self, app_id: i64, cx: &gpui::App) -> Option<RunConfig> {
        let loaded = self.run_configs.get(&app_id)?;
        let local = self.local.read(cx);
        choose_run_config(&loaded.configs, local.run_config(app_id)).cloned()
    }

    /// Loads the app's run configurations once; later changes arrive through
    /// [`reload_run_configs`](Self::reload_run_configs).
    pub fn ensure_run_configs(&mut self, app_id: i64, cx: &mut Context<Self>) {
        if let std::collections::hash_map::Entry::Vacant(slot) = self.run_configs.entry(app_id) {
            slot.insert(RunConfigs::default());
            self.reload_run_configs(app_id, cx);
        }
    }

    pub fn reload_run_configs(&mut self, app_id: i64, cx: &mut Context<Self>) {
        let api = self.api.clone();
        cx.spawn(async move |this, cx| {
            let result = api.run_config().list(app_id, 0).await;
            let _ = this.update(cx, |s, cx| {
                let entry = s.run_configs.entry(app_id).or_default();
                match result {
                    Ok(configs) => {
                        entry.configs = configs;
                        entry.error = None;
                    }
                    Err(e) => {
                        entry.configs = Vec::new();
                        entry.error = Some(if e.message.is_empty() {
                            "Failed to load configurations".into()
                        } else {
                            e.message
                        });
                    }
                }
                entry.loaded = true;
                cx.notify();
            });
        })
        .detach();
    }

    /// Chooses which configuration Start runs for the app (kept per device).
    pub fn select_run_config(&mut self, app_id: i64, kind: &str, cx: &mut Context<Self>) {
        self.local.update(cx, |l, cx| {
            l.set_run_config(app_id, kind);
            cx.notify();
        });
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statuses_compare_without_their_timestamp() {
        let a = StatusEvent {
            app_id: 1,
            running: true,
            ts: 100,
            ..Default::default()
        };
        let mut b = a.clone();
        b.ts = 200;
        assert!(same_status(&a, &b));
        b.running = false;
        assert!(!same_status(&a, &b));
        let ma = HashMap::from([(1, a.clone())]);
        let mut mb = HashMap::from([(1, StatusEvent { ts: 5, ..a.clone() })]);
        assert!(same_statuses(&ma, &mb));
        mb.insert(2, a);
        assert!(!same_statuses(&ma, &mb));
    }
}
