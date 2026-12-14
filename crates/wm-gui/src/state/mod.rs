//! Application state as GPUI entities, and the event pump that keeps it in
//! step with the daemon.
//!
//! * [`WorkspaceStore`], [`AppStore`], [`RunnerStore`], [`SettingsStore`]:
//!   one entity each; views `cx.observe` them to re-render and panels
//!   `cx.subscribe` to their events to refetch.
//! * [`Nav`] holds the [`Route`]; [`Notices`] carries toasts;
//!   [`BlueprintBus`] relays `blueprintEvent`s; [`LocalStore`] is the
//!   per-device JSON state.
//! * [`Stores`] bundles the handles (cheap to clone) with the [`Api`] and owns
//!   the cross-store logic: bootstrap, list reloads, the reload rules of
//!   `App.tsx` ([`plan_data_changed`]) and the optimistic writes.

mod apps;
mod bus;
mod nav;
mod notices;
mod runner;
mod settings;
mod workspaces;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::StreamExt;
use futures::channel::mpsc::UnboundedReceiver;
use gpui::{App, AppContext as _, Entity, EventEmitter, Global};
use wm_api::DataChanged;
use wm_api::types::{self as t, BlueprintLogEvent};

pub use apps::{AppStore, AppStoreEvent};
pub use bus::{DialogKind, ShellBus, ShellRequest};
pub use nav::{Nav, RouteChanged};
pub use notices::{Level, Notice, Notices};
pub use runner::{RunAction, RunConfigs, RunnerStore, StatusChanged, choose_run_config};
pub use settings::{
    NOTIFY_ENABLED_KEY, NOTIFY_IDLE_SECONDS_KEY, NOTIFY_ON_ERROR_KEY, NOTIFY_ON_FINISHED_KEY,
    NOTIFY_ON_IDLE_KEY, NOTIFY_ON_READY_KEY, SettingsChanged, SettingsStore, default_notifications,
    default_setting, setting_on,
};
pub use workspaces::{WorkspaceStore, array_move, logo_key, parse_data_url, pinned_first};

use crate::api::Api;
use crate::link::{Link, LinkEvent, UiEvent};
use crate::local::LocalStore;
use crate::route::{AppTab, Route, normalize_route};

/// Entities whose writes touch one app's data; their ids are app ids (see
/// `api.DataChanged`), so a `dataChanged` event tells which app to refresh
/// (`APP_DATA_ENTITIES` in `App.tsx`).
pub const APP_DATA_ENTITIES: [&str; 8] = [
    "app",
    "envVar",
    "template",
    "configSet",
    "runConfig",
    "note",
    "git",
    "worktreeLinks",
];

/// How often app statuses are polled (`POLL_MS` in `use-app-statuses.ts`).
pub const STATUS_POLL: Duration = Duration::from_secs(4);

/// What a `dataChanged` event asks the UI to do (`handleDataChanged`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataPlan {
    /// A workspace or app was written (by anyone): reload every list. An app
    /// might have moved workspace or been removed, so a reload is the only way
    /// to be sure.
    ReloadLists,
    /// A shared-config write (ids are workspace ids).
    SharedChanged,
    /// Data of the open app changed: panels refetch in place.
    AppData,
    Ignore,
}

/// The exact reload rules of `App.tsx`:
///
/// 1. `workspace` and `app` reload the lists;
/// 2. `sharedSet` signals the shared-config view;
/// 3. with no app open, or for an entity outside [`APP_DATA_ENTITIES`],
///    nothing;
/// 4. otherwise, if the event names app ids and the open app is not one of
///    them, nothing; an empty id list means the write spans rows, so the open
///    app's panels refresh.
pub fn plan_data_changed(event: &DataChanged, selected_app: Option<i64>) -> DataPlan {
    if event.entity == "workspace" || event.entity == "app" {
        return DataPlan::ReloadLists;
    }
    if event.entity == "sharedSet" {
        return DataPlan::SharedChanged;
    }
    let Some(app) = selected_app else {
        return DataPlan::Ignore;
    };
    if !APP_DATA_ENTITIES.contains(&event.entity.as_str()) {
        return DataPlan::Ignore;
    }
    if !event.ids.is_empty() && !event.ids.contains(&app) {
        return DataPlan::Ignore;
    }
    DataPlan::AppData
}

/// `useRunConfigs` reloads on these entities when the ids name the app.
fn affects_run_configs(event: &DataChanged, app_id: i64) -> bool {
    ["runConfig", "configSet", "app"].contains(&event.entity.as_str())
        && event.ids.contains(&app_id)
}

/// Relays `blueprintEvent`s (a blueprint run's output and failure prompts).
#[derive(Default)]
pub struct BlueprintBus;

impl EventEmitter<BlueprintLogEvent> for BlueprintBus {}

/// The code editors installed here (`apps.editors`), loaded once on demand.
#[derive(Default)]
pub struct EditorStore {
    pub editors: Vec<t::Editor>,
    pub loaded: bool,
    loading: bool,
}

impl EditorStore {
    pub fn ensure(&mut self, api: Api, cx: &mut gpui::Context<Self>) {
        if self.loaded || self.loading {
            return;
        }
        self.loading = true;
        cx.spawn(async move |this, cx| {
            let editors = api.apps().editors().await;
            let _ = this.update(cx, |s, cx| {
                s.editors = editors;
                s.loaded = true;
                s.loading = false;
                cx.notify();
            });
        })
        .detach();
    }
}

/// Every store, the API and the per-device state. Cheap to clone.
#[derive(Clone)]
pub struct Stores {
    pub api: Api,
    pub notices: Entity<Notices>,
    pub local: Entity<LocalStore>,
    pub workspaces: Entity<WorkspaceStore>,
    pub apps: Entity<AppStore>,
    pub runner: Entity<RunnerStore>,
    pub settings: Entity<SettingsStore>,
    pub nav: Entity<Nav>,
    pub blueprints: Entity<BlueprintBus>,
    pub shell: Entity<ShellBus>,
    pub editors: Entity<EditorStore>,
    lists: Arc<Mutex<ListLoads>>,
}

/// Bookkeeping of the list loads: one reload in flight and at most one
/// pending, and a sequence so an older answer never replaces a newer one.
#[derive(Default)]
struct ListLoads {
    in_flight: bool,
    pending: bool,
    /// The sequence number of the last load started.
    started: u64,
    /// The sequence number of the last load installed.
    installed: u64,
    /// The link dropped at least once: the next `Connected` is a reconnect.
    had_disconnect: bool,
}

impl ListLoads {
    fn next_seq(&mut self) -> u64 {
        self.started += 1;
        self.started
    }

    /// Whether the answer of load `seq` may be installed (and records it).
    fn accept(&mut self, seq: u64) -> bool {
        if seq < self.installed {
            return false;
        }
        self.installed = seq;
        true
    }
}

impl Global for Stores {}

impl Stores {
    /// Builds the stores. Nothing is loaded yet; see [`start`](Self::start).
    pub fn new(link: Link, local: LocalStore, cx: &mut App) -> Stores {
        let api = Api::new(link);
        let notices = cx.new(|_| Notices::default());
        let local = cx.new(|_| local);
        let workspaces = cx.new(|_| WorkspaceStore::new(api.clone()));
        let apps = cx.new(|_| AppStore::default());
        let runner = cx.new(|_| RunnerStore::new(api.clone(), notices.clone(), local.clone()));
        let settings = cx.new(|_| SettingsStore::new(api.clone(), notices.clone()));
        let nav = cx.new(|_| Nav::default());
        let blueprints = cx.new(|_| BlueprintBus);
        let shell = cx.new(|_| ShellBus);
        let editors = cx.new(|_| EditorStore::default());
        let stores = Stores {
            api,
            notices,
            local,
            workspaces,
            apps,
            runner,
            settings,
            nav,
            blueprints,
            shell,
            editors,
            lists: Arc::default(),
        };

        // The open app drives which terminals the runner keeps.
        let s = stores.clone();
        cx.subscribe(&stores.nav, move |_, ev: &RouteChanged, cx| {
            let app = ev.0.app_id;
            s.runner.update(cx, |r, cx| r.select(app, cx));
        })
        .detach();
        // "Normalize the URL whenever data loads or entities disappear".
        let s = stores.clone();
        cx.observe(&stores.workspaces, move |_, cx| s.normalize(cx))
            .detach();
        let s = stores.clone();
        cx.observe(&stores.apps, move |_, cx| s.normalize(cx))
            .detach();
        let s = stores.clone();
        cx.observe(&stores.nav, move |_, cx| s.normalize(cx))
            .detach();
        cx.set_global(stores.clone());
        stores
    }

    /// Starts the event pump, the first load and the status poll.
    pub fn start(&self, mut events: UnboundedReceiver<LinkEvent>, cx: &mut App) {
        let stores = self.clone();
        cx.spawn(async move |cx| {
            while let Some(first) = events.next().await {
                // A flood of terminal chunks costs one batch (one render), not
                // thousands.
                let mut batch = vec![first];
                while let Ok(more) = events.try_recv() {
                    batch.push(more);
                }
                cx.update(|cx| stores.dispatch(batch, cx));
            }
        })
        .detach();

        self.bootstrap(cx);
        self.settings.update(cx, |s, cx| s.load(cx));

        let stores = self.clone();
        cx.spawn(async move |cx| {
            loop {
                cx.background_executor().timer(STATUS_POLL).await;
                let ids = stores.workspaces.read_with(cx, |w, _| w.ids());
                stores
                    .runner
                    .update(cx, |r, cx| r.refresh_statuses(ids, cx));
            }
        })
        .detach();
    }

    // ------------------------------------------------------------- pump

    /// Maps a batch of link events to state changes. This is the event pump's
    /// whole logic, so tests drive it directly.
    pub fn dispatch(&self, batch: Vec<LinkEvent>, cx: &mut App) {
        let mut reload = false;
        let mut reopen = false;
        for ev in batch {
            match ev {
                LinkEvent::Connected => {
                    self.workspaces.update(cx, |w, cx| {
                        w.connected = true;
                        cx.notify();
                    });
                    // Events may have been missed while disconnected: reload
                    // the lists (as `reloadAll` does for the web UI) and rebuild
                    // the open app's terminals. The first connection is not a
                    // reconnect: `bootstrap` loads the lists, unless it
                    // already failed.
                    let reconnect = self.lists.lock().unwrap().had_disconnect
                        || self.workspaces.read(cx).server_error.is_some();
                    if reconnect {
                        reload = true;
                        reopen = true;
                    }
                }
                LinkEvent::Disconnected => {
                    self.lists.lock().unwrap().had_disconnect = true;
                    self.workspaces.update(cx, |w, cx| {
                        w.connected = false;
                        cx.notify();
                    });
                }
                LinkEvent::Daemon(UiEvent::Log(l)) => {
                    self.runner.update(cx, |r, cx| r.on_log(l, cx));
                }
                LinkEvent::Daemon(UiEvent::Status(s)) => {
                    self.runner.update(cx, |r, cx| r.on_status(s, cx));
                }
                LinkEvent::Daemon(UiEvent::DataChanged(d)) => {
                    if self.on_data_changed(&d, cx) {
                        reload = true;
                    }
                }
                LinkEvent::Daemon(UiEvent::Blueprint(b)) => {
                    self.blueprints.update(cx, |_, cx| cx.emit(b));
                }
                LinkEvent::Daemon(UiEvent::Other(_)) => {}
            }
        }
        if reopen && let Some(app) = self.nav.read(cx).route().app_id {
            self.runner.update(cx, |r, cx| r.open_app(app, cx));
        }
        if reload {
            self.reload_lists(cx);
        }
    }

    /// Applies one `dataChanged`. Returns whether the lists must be reloaded.
    fn on_data_changed(&self, d: &DataChanged, cx: &mut App) -> bool {
        // Run configurations reload on their own rule.
        let tracked: Vec<i64> = self.runner.read(cx).run_configs.keys().copied().collect();
        for app in tracked {
            if affects_run_configs(d, app) {
                self.runner
                    .update(cx, |r, cx| r.reload_run_configs(app, cx));
            }
        }
        let selected = self.nav.read(cx).route().app_id;
        match plan_data_changed(d, selected) {
            DataPlan::ReloadLists => true,
            DataPlan::SharedChanged => {
                self.apps
                    .update(cx, |a, cx| a.signal_shared(d.ids.clone(), cx));
                false
            }
            DataPlan::AppData => {
                self.apps
                    .update(cx, |a, cx| a.signal_app_data(&d.entity, cx));
                false
            }
            DataPlan::Ignore => false,
        }
    }

    // ---------------------------------------------------------- loading

    /// The first load (`bootstrap` in `App.tsx`): picks up variables a shared
    /// script added, then loads workspaces and apps. A failure becomes the
    /// "Could not load your workspaces" state plus a toast.
    pub fn bootstrap(&self, cx: &mut App) {
        self.workspaces.update(cx, |w, cx| {
            w.loading = true;
            w.server_error = None;
            cx.notify();
        });
        // Picks up variables a shared script added, in the background: it
        // announces what it adds (`dataChanged`), so the lists need not wait.
        let api = self.api.clone();
        cx.spawn(async move |_| {
            let _ = api.shared_sets().refresh().await;
        })
        .detach();
        let stores = self.clone();
        let seq = self.lists.lock().unwrap().next_seq();
        cx.spawn(async move |cx| {
            let result = stores.fetch_lists().await;
            cx.update(|cx| {
                match result {
                    Ok((list, apps)) => {
                        if stores.lists.lock().unwrap().accept(seq) {
                            stores.install_lists(list, apps, cx);
                        }
                    }
                    Err(e) => {
                        let message = if e.message.is_empty() {
                            "Failed to load data".to_string()
                        } else {
                            e.message
                        };
                        stores.workspaces.update(cx, |w, cx| {
                            w.server_error = Some(message.clone());
                            cx.notify();
                        });
                        stores.notices.update(cx, |n, cx| n.error(message, cx));
                    }
                }
                stores.workspaces.update(cx, |w, cx| {
                    w.loading = false;
                    w.connecting = false;
                    cx.notify();
                });
            });
        })
        .detach();
    }

    /// Retries the first load (`retryServer`).
    pub fn retry(&self, cx: &mut App) {
        self.workspaces.update(cx, |w, cx| {
            w.connecting = true;
            cx.notify();
        });
        self.bootstrap(cx);
    }

    /// Reloads every workspace and its apps (`reloadLists`): a write by
    /// another client can move an app between workspaces or remove one, so a
    /// reload is the only way to be sure the sidebar is right.
    ///
    /// Reloads coalesce: while one is in flight, any number of requests make
    /// one more reload once it ends.
    pub fn reload_lists(&self, cx: &mut App) {
        {
            let mut l = self.lists.lock().unwrap();
            if l.in_flight {
                l.pending = true;
                return;
            }
            l.in_flight = true;
        }
        let stores = self.clone();
        cx.spawn(async move |cx| {
            loop {
                let seq = stores.lists.lock().unwrap().next_seq();
                let result = stores.fetch_lists().await;
                cx.update(|cx| match result {
                    Ok((list, apps)) => {
                        if stores.lists.lock().unwrap().accept(seq) {
                            stores.install_lists(list, apps, cx);
                        }
                    }
                    Err(e) => {
                        let msg = if e.message.is_empty() {
                            "Failed to reload data".to_string()
                        } else {
                            e.message
                        };
                        stores.notices.update(cx, |n, cx| n.error(msg, cx));
                    }
                });
                let mut l = stores.lists.lock().unwrap();
                if l.pending {
                    l.pending = false;
                } else {
                    l.in_flight = false;
                    break;
                }
            }
        })
        .detach();
    }

    async fn fetch_lists(
        &self,
    ) -> crate::api::Result<(
        Vec<t::Workspace>,
        std::collections::HashMap<i64, Vec<t::App>>,
    )> {
        let list = self.api.workspaces().list().await?;
        let fetched = futures::future::join_all(list.iter().map(|w| {
            let api = self.api.clone();
            let id = w.id;
            async move { (id, api.apps().list(id).await) }
        }))
        .await;
        let mut apps = std::collections::HashMap::new();
        for (id, r) in fetched {
            apps.insert(id, r?);
        }
        Ok((list, apps))
    }

    fn install_lists(
        &self,
        list: Vec<t::Workspace>,
        apps: std::collections::HashMap<i64, Vec<t::App>>,
        cx: &mut App,
    ) {
        let ids: Vec<i64> = list.iter().map(|w| w.id).collect();
        self.workspaces.update(cx, |w, cx| {
            w.set_all(list, cx);
            w.prune_logos();
        });
        self.apps.update(cx, |a, cx| a.set_all(apps, cx));
        // Statuses follow the workspace set (`useAppStatuses` refreshes when
        // the ids change).
        self.runner.update(cx, |r, cx| r.refresh_statuses(ids, cx));
    }

    /// Loads one workspace's apps (`loadApps`).
    pub fn load_apps(&self, workspace_id: i64, cx: &mut App) {
        let stores = self.clone();
        cx.spawn(async move |cx| {
            if let Ok(list) = stores.api.apps().list(workspace_id).await {
                cx.update(|cx| {
                    stores
                        .apps
                        .update(cx, |a, cx| a.set_workspace(workspace_id, list, cx));
                });
            }
        })
        .detach();
    }

    // ------------------------------------------------------- navigation

    /// "Normalize the URL" (see [`normalize_route`]).
    pub fn normalize(&self, cx: &mut App) {
        let route = self.nav.read(cx).route();
        let (loading, workspaces) = {
            let w = self.workspaces.read(cx);
            (w.loading, w.workspaces.clone())
        };
        let apps = self.apps.read(cx);
        let target = normalize_route(&route, loading, &workspaces, |id| apps.apps(id));
        if let Some(target) = target {
            // Replace, not push: the back button must not return to a route
            // that is only normalized again.
            self.nav.update(cx, |n, cx| n.replace(target, cx));
        }
    }

    pub fn route(&self, cx: &App) -> Route {
        self.nav.read(cx).route()
    }

    pub fn navigate(&self, route: Route, cx: &mut App) {
        self.nav.update(cx, |n, cx| n.navigate(route, cx));
    }

    pub fn go_home(&self, cx: &mut App) {
        self.navigate(Route::home(), cx);
    }

    /// `handleSelectWorkspace`: opens the workspace, loading its apps if they
    /// are not known yet.
    pub fn go_workspace(&self, id: i64, cx: &mut App) {
        if self.workspaces.read(cx).get(id).is_none() {
            return;
        }
        if !self.apps.read(cx).has_workspace(id) {
            self.load_apps(id, cx);
        }
        self.navigate(Route::workspace(id), cx);
    }

    /// `handleSelectApp` / `handleGoApp`: opens an app on `tab`.
    pub fn go_app(&self, workspace_id: i64, app_id: i64, tab: AppTab, cx: &mut App) {
        let (has_ws, app) = {
            let has_ws = self.workspaces.read(cx).get(workspace_id).is_some();
            let app = self.apps.read(cx).find_in(workspace_id, app_id).cloned();
            (has_ws, app)
        };
        if let (true, Some(app)) = (has_ws, app) {
            self.navigate(Route::app(workspace_id, &app, tab), cx);
        }
    }

    /// `handleTabChange`: switches the open app's tab.
    pub fn go_tab(&self, tab: AppTab, cx: &mut App) {
        let r = self.route(cx);
        if let (Some(ws), Some(app)) = (r.workspace_id, r.app_id) {
            self.go_app(ws, app, tab, cx);
        }
    }

    // ----------------------------------------------- optimistic writes

    /// `handleReorderApps`: applies the order at once, saves it, and on
    /// failure toasts and reloads the saved order.
    pub fn reorder_apps(&self, workspace_id: i64, ids: Vec<i64>, cx: &mut App) {
        self.apps
            .update(cx, |a, cx| a.apply_order(workspace_id, &ids, cx));
        let stores = self.clone();
        cx.spawn(async move |cx| {
            if let Err(e) = stores.api.apps().reorder(workspace_id, &ids).await {
                cx.update(|cx| {
                    stores.toast_error(&e.message, "Failed to save the new order", cx);
                    stores.load_apps(workspace_id, cx);
                });
            }
        })
        .detach();
    }

    /// `handleReorderWorkspaces`.
    pub fn reorder_workspaces(&self, ids: Vec<i64>, cx: &mut App) {
        self.workspaces.update(cx, |w, cx| w.apply_order(&ids, cx));
        let stores = self.clone();
        cx.spawn(async move |cx| {
            if let Err(e) = stores.api.workspaces().reorder(&ids).await {
                cx.update(|cx| {
                    stores.toast_error(&e.message, "Failed to save the new order", cx);
                    stores.reload_lists(cx);
                });
            }
        })
        .detach();
    }

    /// `handleSetPinned`.
    pub fn set_pinned(&self, id: i64, pinned: bool, cx: &mut App) {
        self.workspaces
            .update(cx, |w, cx| w.set_pinned_local(id, pinned, cx));
        let stores = self.clone();
        cx.spawn(async move |cx| {
            if let Err(e) = stores.api.workspaces().set_pinned(id, pinned).await {
                cx.update(|cx| {
                    stores.toast_error(&e.message, "Failed to save the pin", cx);
                    stores.reload_lists(cx);
                });
            }
        })
        .detach();
    }

    /// Folders dropped on the window become apps in the open workspace, or in a
    /// new "Default" workspace when none is open (`handleDropPaths`).
    pub fn drop_paths(&self, paths: Vec<std::path::PathBuf>, cx: &mut App) {
        if self.workspaces.read(cx).loading {
            return;
        }
        let stores = self.clone();
        let selected = self.route(cx).workspace_id;
        cx.spawn(async move |cx| {
            let mut folders: Vec<(String, String)> = Vec::new();
            for dropped in paths {
                let text = dropped.to_string_lossy().into_owned();
                match crate::api::validate_path(&text) {
                    Ok(r) if r.ok && !r.path.is_empty() => {
                        folders.push((crate::shell::folder_name(&r.path), r.path))
                    }
                    Ok(r) => {
                        let msg = if r.error.is_empty() {
                            format!("Cannot add {text}")
                        } else {
                            r.error
                        };
                        cx.update(|cx| stores.toast_error(&msg, "", cx));
                    }
                    Err(e) => cx.update(|cx| {
                        stores.toast_error(&e.message, "Failed to read dropped item", cx)
                    }),
                }
            }
            if folders.is_empty() {
                return;
            }
            let selected =
                selected.filter(|id| cx.update(|cx| stores.workspaces.read(cx).get(*id).is_some()));
            let target = match selected {
                Some(id) => id,
                None => {
                    let created = stores
                        .api
                        .workspaces()
                        .create(&t::WorkspaceCreateInput {
                            name: "Default".into(),
                            ..Default::default()
                        })
                        .await;
                    match created {
                        Ok(w) => {
                            let id = w.id;
                            cx.update(|cx| {
                                stores.workspaces.update(cx, |s, cx| s.upsert(w, cx));
                                stores
                                    .apps
                                    .update(cx, |a, cx| a.set_workspace(id, vec![], cx));
                            });
                            id
                        }
                        Err(e) => {
                            cx.update(|cx| {
                                stores.toast_error(&e.message, "Failed to create workspace", cx)
                            });
                            return;
                        }
                    }
                }
            };
            let target_name = cx.update(|cx| {
                stores
                    .workspaces
                    .read(cx)
                    .get(target)
                    .map(|w| w.name.clone())
                    .unwrap_or_default()
            });
            let mut last: Option<t::App> = None;
            for (name, path) in folders {
                let created = stores
                    .api
                    .apps()
                    .create(
                        target,
                        &t::AppCreateInput {
                            name: name.clone(),
                            project_path: path,
                        },
                    )
                    .await;
                cx.update(|cx| match created {
                    Ok(app) => {
                        stores.apps.update(cx, |a, cx| a.upsert(app.clone(), cx));
                        stores.toast_success(format!("Added {} to {target_name}", app.name), cx);
                        last = Some(app);
                    }
                    Err(e) => stores.toast_error(&e.message, &format!("Failed to add {name}"), cx),
                });
            }
            cx.update(|cx| match &last {
                Some(app) => stores.go_app(target, app.id, AppTab::Env, cx),
                None => stores.go_workspace(target, cx),
            });
        })
        .detach();
    }

    /// Toasts `message`, or `fallback` when it is empty.
    pub fn toast_error(&self, message: &str, fallback: &str, cx: &mut App) {
        let text = if message.is_empty() {
            fallback
        } else {
            message
        }
        .to_string();
        self.notices.update(cx, |n, cx| n.error(text, cx));
    }

    pub fn toast_success(&self, message: impl Into<String>, cx: &mut App) {
        let m = message.into();
        self.notices.update(cx, |n, cx| n.success(m, cx));
    }

    pub fn toast_warning(&self, message: impl Into<String>, cx: &mut App) {
        let m = message.into();
        self.notices.update(cx, |n, cx| n.warning(m, cx));
    }

    pub fn toast_info(&self, message: impl Into<String>, cx: &mut App) {
        let m = message.into();
        self.notices.update(cx, |n, cx| n.info(m, cx));
    }

    /// Asks the shell for a dialog, the settings, the palette, ...
    pub fn request(&self, request: ShellRequest, cx: &mut App) {
        self.shell.update(cx, |_, cx| cx.emit(request));
    }
}

#[cfg(test)]
mod tests;
