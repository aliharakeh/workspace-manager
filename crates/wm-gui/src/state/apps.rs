//! `AppStore`: the apps of every workspace, and the "something changed"
//! signals panels refetch on (the `appDataEpoch` and `sharedEpoch` of
//! `App.tsx`, as events).

use std::collections::HashMap;

use gpui::{Context, EventEmitter};
use wm_api::types::App;

/// What panels subscribe to (`cx.subscribe(&stores.apps, ...)`).
#[derive(Debug, Clone, PartialEq)]
pub enum AppStoreEvent {
    /// Another writer changed data of the open app (`APP_DATA_ENTITIES`, the
    /// ids include the open app or are empty). Refetch the panel's data in
    /// place; `entity` says what kind (`"envVar"`, `"template"`, ...).
    AppDataChanged { entity: String },
    /// A shared-config write (ids are workspace ids): for the open
    /// workspace's shared config dialog.
    SharedChanged { ids: Vec<i64> },
}

#[derive(Default)]
pub struct AppStore {
    /// Apps per workspace, in the daemon's `sort_order`. Never re-sorted.
    pub by_workspace: HashMap<i64, Vec<App>>,
    /// Counts of the signals above, for views that poll instead of subscribe.
    pub app_data_epoch: u64,
    pub shared_epoch: u64,
}

impl EventEmitter<AppStoreEvent> for AppStore {}

impl AppStore {
    pub fn apps(&self, workspace_id: i64) -> Vec<App> {
        self.by_workspace
            .get(&workspace_id)
            .cloned()
            .unwrap_or_default()
    }

    pub fn has_workspace(&self, workspace_id: i64) -> bool {
        self.by_workspace.contains_key(&workspace_id)
    }

    pub fn find(&self, app_id: i64) -> Option<App> {
        self.by_workspace
            .values()
            .flat_map(|v| v.iter())
            .find(|a| a.id == app_id)
            .cloned()
    }

    pub fn find_in(&self, workspace_id: i64, app_id: i64) -> Option<&App> {
        self.by_workspace
            .get(&workspace_id)?
            .iter()
            .find(|a| a.id == app_id)
    }

    /// Replaces everything (a full reload).
    pub fn set_all(&mut self, all: HashMap<i64, Vec<App>>, cx: &mut Context<Self>) {
        if self.by_workspace == all {
            return;
        }
        self.by_workspace = all;
        cx.notify();
    }

    pub fn set_workspace(&mut self, workspace_id: i64, apps: Vec<App>, cx: &mut Context<Self>) {
        self.by_workspace.insert(workspace_id, apps);
        cx.notify();
    }

    /// Adds or replaces one app (`handleAppSaved` / `handleAppChange`).
    pub fn upsert(&mut self, app: App, cx: &mut Context<Self>) {
        let list = self.by_workspace.entry(app.workspace_id).or_default();
        match list.iter_mut().find(|a| a.id == app.id) {
            Some(slot) => *slot = app,
            None => list.push(app),
        }
        cx.notify();
    }

    pub fn remove(&mut self, workspace_id: i64, app_id: i64, cx: &mut Context<Self>) {
        if let Some(list) = self.by_workspace.get_mut(&workspace_id) {
            list.retain(|a| a.id != app_id);
        }
        cx.notify();
    }

    pub fn remove_workspace(&mut self, workspace_id: i64, cx: &mut Context<Self>) {
        self.by_workspace.remove(&workspace_id);
        cx.notify();
    }

    /// Applies a drag-and-drop order at once (`handleReorderApps`): ids that
    /// no longer exist are dropped, as in React.
    pub fn apply_order(&mut self, workspace_id: i64, ids: &[i64], cx: &mut Context<Self>) {
        let current = self.apps(workspace_id);
        let next: Vec<App> = ids
            .iter()
            .filter_map(|id| current.iter().find(|a| a.id == *id).cloned())
            .collect();
        self.by_workspace.insert(workspace_id, next);
        cx.notify();
    }

    pub fn signal_app_data(&mut self, entity: &str, cx: &mut Context<Self>) {
        self.app_data_epoch += 1;
        cx.emit(AppStoreEvent::AppDataChanged {
            entity: entity.to_string(),
        });
    }

    pub fn signal_shared(&mut self, ids: Vec<i64>, cx: &mut Context<Self>) {
        self.shared_epoch += 1;
        cx.emit(AppStoreEvent::SharedChanged { ids });
    }
}
