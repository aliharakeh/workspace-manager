//! Port of `repo_apps.go`.

use crate::db::{Q, bool_int};
use crate::error::{Error, Result};
use crate::models::AppRow;
use std::collections::HashSet;
use wm_api::types as t;

pub fn app_from_row(r: &AppRow) -> t::App {
    t::App {
        id: r.id,
        workspace_id: r.workspace_id,
        name: r.name.clone(),
        project_path: r.project_path.clone(),
        active_config_set_id: r.active_config_set_id,
        active_config_set_name: r.active_config_set_name.clone(),
        exclude_from_start_all: r.exclude_from_start_all != 0,
        created_at: r.created_at.clone(),
        updated_at: r.updated_at.clone(),
    }
}

impl Q<'_> {
    pub fn get_app_t(&self, id: i64) -> Result<t::App> {
        let row = self
            .get_app(id)?
            .ok_or_else(|| Error::msg("App not found"))?;
        Ok(app_from_row(&row))
    }

    pub fn list_apps_by_workspace_t(&self, workspace_id: i64) -> Result<Vec<t::App>> {
        Ok(self
            .list_apps_by_workspace(workspace_id)?
            .iter()
            .map(app_from_row)
            .collect())
    }

    /// Stores the order of a workspace's apps: `ids` lists every app in the
    /// workspace, first to last.
    pub fn reorder_apps_t(&self, workspace_id: i64, ids: &[i64]) -> Result<()> {
        let current = self.list_apps_by_workspace(workspace_id)?;
        if ids.len() != current.len() {
            return Err(Error::msg("order must list every app in the workspace"));
        }
        let mut known: HashSet<i64> = current.iter().map(|a| a.id).collect();
        for id in ids {
            if !known.contains(id) {
                return Err(Error::msg(format!("App {id} is not in this workspace")));
            }
            known.remove(id);
        }
        if !known.is_empty() {
            return Err(Error::msg("order lists an app twice"));
        }
        self.atomic(|q| {
            for (i, id) in ids.iter().enumerate() {
                q.set_app_sort_order(i as i64, *id, workspace_id)?;
            }
            Ok(())
        })
    }

    /// Creates the app with its "Default" config set, which becomes active.
    pub fn create_app_t(
        &self,
        workspace_id: i64,
        name: &str,
        project_path: &str,
    ) -> Result<t::App> {
        let id = self.atomic(|q| {
            let app = q.create_app(workspace_id, name, project_path)?;
            let set = q.create_config_set(app.id, "Default")?;
            q.set_active_config_set(Some(set.id), app.id)?;
            Ok(app.id)
        })?;
        self.get_app_t(id)
    }

    pub fn update_app_t(
        &self,
        id: i64,
        name: Option<&str>,
        project_path: Option<&str>,
    ) -> Result<t::App> {
        let existing = self
            .get_app(id)?
            .ok_or_else(|| Error::msg("App not found"))?;
        self.update_app(
            name.unwrap_or(&existing.name),
            project_path.unwrap_or(&existing.project_path),
            id,
        )?;
        self.get_app_t(id)
    }

    /// Stores whether the workspace's "Start all" skips the app.
    pub fn set_app_exclude_from_start_all_t(&self, id: i64, exclude: bool) -> Result<()> {
        self.set_app_exclude_from_start_all(bool_int(exclude), id)
    }
}
