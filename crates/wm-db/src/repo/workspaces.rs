//! Port of `repo_workspaces.go`.

use crate::db::Q;
use crate::error::{Error, Result};
use crate::logos;
use crate::models::Workspace;
use crate::queries::UpdateWorkspaceParams;
use std::collections::HashSet;
use std::path::Path;
use wm_api::types as t;

pub fn workspace_from(row: &Workspace, data_dir: &Path) -> t::Workspace {
    t::Workspace {
        id: row.id,
        name: row.name.clone(),
        color: row.color.clone(),
        logo_path: logos::logo_path(data_dir, row.icon.as_deref()),
        pinned: row.pinned != 0,
        created_at: row.created_at.clone(),
        updated_at: row.updated_at.clone(),
    }
}

impl Q<'_> {
    pub fn list_workspaces_t(&self) -> Result<Vec<t::Workspace>> {
        Ok(self
            .list_workspaces()?
            .iter()
            .map(|r| workspace_from(r, self.data_dir()))
            .collect())
    }

    pub fn get_workspace_t(&self, id: i64) -> Result<t::Workspace> {
        let row = self
            .get_workspace(id)?
            .ok_or_else(|| Error::msg("Workspace not found"))?;
        Ok(workspace_from(&row, self.data_dir()))
    }

    /// `logo` is a stored logo's file name or `None`.
    pub fn create_workspace_t(
        &self,
        name: &str,
        logo: Option<&str>,
        color: Option<&str>,
    ) -> Result<t::Workspace> {
        let row = self.create_workspace(name, logo, color)?;
        Ok(workspace_from(&row, self.data_dir()))
    }

    /// Changes the fields that are set. `logo` and `color` are `None` to keep
    /// the current value, `Some(None)` to clear it and `Some(Some(v))` to set
    /// it (Go: a value plus a `*Set` flag). `logo` is a stored logo's file
    /// name. Returns the workspace and the logo file name it had before.
    pub fn update_workspace_t(
        &self,
        id: i64,
        name: Option<&str>,
        logo: Option<Option<&str>>,
        color: Option<Option<&str>>,
    ) -> Result<(t::Workspace, Option<String>)> {
        let existing = self
            .get_workspace(id)?
            .ok_or_else(|| Error::msg("Workspace not found"))?;
        let next_icon = match logo {
            Some(l) => l.map(str::to_string),
            None => existing.icon.clone(),
        };
        let next_color = match color {
            Some(c) => c.map(str::to_string),
            None => existing.color.clone(),
        };
        let row = self
            .update_workspace(&UpdateWorkspaceParams {
                name: name.unwrap_or(&existing.name).to_string(),
                icon: next_icon,
                color: next_color,
                id,
            })?
            .ok_or_else(|| Error::msg("Workspace not found"))?;
        Ok((workspace_from(&row, self.data_dir()), existing.icon))
    }

    /// Stores the order of the workspaces: `ids` lists every workspace, first
    /// to last.
    pub fn reorder_workspaces_t(&self, ids: &[i64]) -> Result<()> {
        let current = self.list_workspaces()?;
        if ids.len() != current.len() {
            return Err(Error::msg("order must list every workspace"));
        }
        let mut known: HashSet<i64> = current.iter().map(|w| w.id).collect();
        for id in ids {
            if !known.remove(id) {
                return Err(Error::msg(format!(
                    "Workspace {id} does not exist or is listed twice"
                )));
            }
        }
        self.atomic(|q| {
            for (i, id) in ids.iter().enumerate() {
                q.set_workspace_sort_order(i as i64, *id)?;
            }
            Ok(())
        })
    }

    /// Pins or unpins a workspace and returns it.
    pub fn set_workspace_pinned_t(&self, id: i64, pinned: bool) -> Result<t::Workspace> {
        if self.set_workspace_pinned(i64::from(pinned), id)? == 0 {
            return Err(Error::msg("Workspace not found"));
        }
        self.get_workspace_t(id)
    }

    /// The file name of the workspace's stored logo, or `None` when it has none.
    pub fn workspace_logo_name(&self, id: i64) -> Result<Option<String>> {
        let row = self
            .get_workspace(id)?
            .ok_or_else(|| Error::msg("Workspace not found"))?;
        Ok(row.icon.filter(|i| logos::is_logo_name(i)))
    }
}
