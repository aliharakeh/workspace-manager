//! Shared config (port of `shared.go`): a workspace owns config sets of env
//! vars. An app config set links to one and takes its variables as env_vars
//! rows that carry `shared_var_id`. Those rows are live: every write to a
//! workspace variable rewrites them in the same transaction, so nothing reading
//! `env_vars` needs to know about sharing. They are read-only in the app.

use std::collections::{HashMap, HashSet};

use wm_api::types as t;
use wm_api::{Error, Result, errf};
use wm_db::models;
use wm_db::queries::{
    CreateWorkspaceEnvVarParams, PropagateSharedEnvVarParams, UpdateWorkspaceEnvVarParams,
};
use wm_db::{bool_int, env_var_from};

use super::envfields::{merge_env_update, new_env_fields};
use super::{Ops, ok};

pub(crate) fn shared_set_from(row: &models::WorkspaceConfigSet) -> t::SharedSet {
    t::SharedSet {
        id: row.id,
        workspace_id: row.workspace_id,
        name: row.name.clone(),
        created_at: row.created_at.clone(),
        updated_at: row.updated_at.clone(),
    }
}

/// Views a workspace variable as an `EnvVar` so the option and value rules of
/// app variables apply to it unchanged.
pub(crate) fn shared_var_as_env(row: &models::WorkspaceEnvVar) -> t::EnvVar {
    env_var_from(&models::EnvVar {
        id: row.id,
        config_set_id: row.workspace_config_set_id,
        key: row.key.clone(),
        value: row.value.clone(),
        private: row.private,
        options: row.options.clone(),
        selected: row.selected.clone(),
        shared_var_id: None,
        created_at: row.created_at.clone(),
        updated_at: row.updated_at.clone(),
    })
}

pub(crate) fn shared_var_from(
    row: &models::WorkspaceEnvVar,
    used_by: Vec<t::SharedUsage>,
) -> t::SharedEnvVar {
    let e = shared_var_as_env(row);
    t::SharedEnvVar {
        id: row.id,
        set_id: row.workspace_config_set_id,
        key: row.key.clone(),
        value: row.value.clone(),
        private: e.private,
        options: e.options,
        selected: e.selected,
        used_by,
        created_at: row.created_at.clone(),
        updated_at: row.updated_at.clone(),
    }
}

/// The distinct app ids of usage rows, in order.
fn apps_of(usage: &[t::SharedUsage]) -> Vec<i64> {
    let mut seen = HashSet::new();
    let mut ids = Vec::new();
    for u in usage {
        if seen.insert(u.app_id) {
            ids.push(u.app_id);
        }
    }
    ids
}

fn no_rows() -> wm_db::Error {
    wm_db::Error::msg("sql: no rows in result set")
}

impl Ops {
    pub(crate) fn get_shared_set(&self, id: i64) -> Result<models::WorkspaceConfigSet> {
        self.db
            .with(|q| q.get_workspace_config_set(id))?
            .ok_or_else(|| Error::not_found("Shared config set not found"))
    }

    pub(crate) fn get_shared_var(&self, id: i64) -> Result<models::WorkspaceEnvVar> {
        self.db
            .with(|q| q.get_workspace_env_var(id))?
            .ok_or_else(|| Error::not_found("Shared variable not found"))
    }

    /// Who uses each variable of a shared set, keyed by variable id.
    fn usage_by_set(&self, set_id: i64) -> Result<HashMap<i64, Vec<t::SharedUsage>>> {
        let rows = self.db.with(|q| q.list_shared_usage_by_set(set_id))?;
        let mut out: HashMap<i64, Vec<t::SharedUsage>> = HashMap::new();
        for r in rows {
            let Some(vid) = r.shared_var_id else { continue };
            out.entry(vid).or_default().push(t::SharedUsage {
                app_id: r.app_id,
                app_name: r.app_name,
                config_set_id: r.config_set_id,
                config_set_name: r.config_set_name,
            });
        }
        Ok(out)
    }

    pub fn shared_sets_list(&self, workspace_id: i64) -> Result<Vec<t::SharedSet>> {
        self.db.with(|q| q.get_workspace_t(workspace_id))?;
        let rows = self
            .db
            .with(|q| q.list_workspace_config_sets(workspace_id))?;
        Ok(rows.iter().map(shared_set_from).collect())
    }

    /// A shared set with its variables and where each is used.
    pub fn shared_sets_get(&self, id: i64) -> Result<t::SharedSetDetail> {
        let set = self.get_shared_set(id)?;
        let rows = self.db.with(|q| q.list_workspace_env_vars(id))?;
        let mut usage = self.usage_by_set(id)?;
        let vars = rows
            .iter()
            .map(|r| shared_var_from(r, usage.remove(&r.id).unwrap_or_default()))
            .collect();
        Ok(t::SharedSetDetail {
            set: shared_set_from(&set),
            vars,
        })
    }

    /// One workspace variable.
    pub fn shared_vars_get(&self, id: i64) -> Result<t::SharedEnvVar> {
        let row = self.get_shared_var(id)?;
        let mut usage = self.usage_by_set(row.workspace_config_set_id)?;
        Ok(shared_var_from(&row, usage.remove(&id).unwrap_or_default()))
    }

    pub fn shared_sets_create(&self, workspace_id: i64, name: &str) -> Result<t::SharedSet> {
        self.db.with(|q| q.get_workspace_t(workspace_id))?;
        let name = name.trim();
        if name.is_empty() {
            return Err(Error::failed("name is required"));
        }
        let row = self
            .db
            .with(|q| q.create_workspace_config_set(workspace_id, name))
            .map_err(|e| e.or_unique("A shared config set with this name already exists"))?;
        self.changed("sharedSet", &[workspace_id]);
        Ok(shared_set_from(&row))
    }

    pub fn shared_sets_rename(&self, id: i64, name: &str) -> Result<t::SharedSet> {
        let name = name.trim();
        if name.is_empty() {
            return Err(Error::failed("name is required"));
        }
        self.get_shared_set(id)?;
        let row = self
            .db
            .with(|q| q.update_workspace_config_set(name, id))
            .map_err(|e| e.or_unique("A shared config set with this name already exists"))?
            .ok_or_else(|| Error::failed(no_rows().to_string()))?;
        self.changed("sharedSet", &[row.workspace_id]);
        // Linked config sets show the set's name.
        if let Ok(apps) = self.db.with(|q| q.list_apps_linked_to_shared_set(id)) {
            self.changed("configSet", &apps);
        }
        Ok(shared_set_from(&row))
    }

    /// Removes a shared set. Its variables go with it, and so do the rows
    /// mirroring them in app config sets, which become unlinked.
    pub fn shared_sets_delete(&self, id: i64) -> Result<t::OkResult> {
        let set = self.get_shared_set(id)?;
        let apps = self
            .db
            .with(|q| q.list_apps_linked_to_shared_set(id))
            .unwrap_or_default();
        self.db.with(|q| q.delete_workspace_config_set(id))?;
        self.changed("sharedSet", &[set.workspace_id]);
        self.changed("configSet", &apps);
        self.changed("envVar", &apps);
        Ok(ok())
    }

    pub fn shared_vars_create(
        &self,
        set_id: i64,
        body: t::EnvVarCreateInput,
    ) -> Result<t::SharedEnvVar> {
        let set = self.get_shared_set(set_id)?;
        let f = new_env_fields(&body)?;
        // One transaction: the variable and its mirrored rows land together.
        let (row, apps) = self.db.tx(|q| {
            let row = q
                .create_workspace_env_var(&CreateWorkspaceEnvVarParams {
                    workspace_config_set_id: set_id,
                    key: f.key.clone(),
                    value: f.value.clone(),
                    private: bool_int(f.private),
                    options: f.options.clone(),
                    selected: f.selected.clone(),
                })
                .map_err(|e| {
                    e.or_unique("Variable key already exists in this shared config set")
                })?;
            // Every config set linked to this one takes the new variable.
            let apps = self.mirror_shared_set(q, set_id, false)?;
            Ok((row, apps))
        })?;
        self.changed("sharedSet", &[set.workspace_id]);
        self.changed("envVar", &apps);
        Ok(shared_var_from(&row, Vec::new()))
    }

    /// Changes a workspace variable and every app row mirroring it, in one
    /// transaction. A rename that would collide with a variable already in a
    /// linked app config set is refused, naming where.
    pub fn shared_vars_update(
        &self,
        id: i64,
        body: t::EnvVarUpdateInput,
    ) -> Result<t::SharedEnvVar> {
        let existing = self.get_shared_var(id)?;
        let f = merge_env_update(&shared_var_as_env(&existing), &body)?;
        let row = self.db.tx(|q| {
            if f.key != existing.key {
                let clashes = q.list_shared_rename_conflicts(id, &f.key)?;
                if !clashes.is_empty() {
                    let wh: Vec<String> = clashes
                        .iter()
                        .map(|c| format!("{} / {}", c.app_name, c.config_set_name))
                        .collect();
                    return Err(errf!(
                        Conflict,
                        "Cannot rename to {}: it already exists in {}",
                        f.key,
                        wh.join(", ")
                    )
                    .into());
                }
            }
            let row = q
                .update_workspace_env_var(&UpdateWorkspaceEnvVarParams {
                    key: f.key.clone(),
                    value: f.value.clone(),
                    private: bool_int(f.private),
                    options: f.options.clone(),
                    selected: f.selected.clone(),
                    id,
                })
                .map_err(|e| e.or_unique("Variable key already exists in this shared config set"))?
                .ok_or_else(no_rows)?;
            q.propagate_shared_env_var(&PropagateSharedEnvVarParams {
                key: f.key.clone(),
                value: f.value.clone(),
                private: bool_int(f.private),
                options: f.options.clone(),
                selected: f.selected.clone(),
                shared_var_id: id,
            })?;
            Ok(row)
        })?;
        let mut usage = self.usage_by_set(row.workspace_config_set_id)?;
        let used = usage.remove(&id).unwrap_or_default();
        if let Ok(set) = self.get_shared_set(row.workspace_config_set_id) {
            self.changed("sharedSet", &[set.workspace_id]);
        }
        self.changed("envVar", &apps_of(&used));
        Ok(shared_var_from(&row, used))
    }

    /// Removes a workspace variable; the rows mirroring it in app config sets
    /// are removed with it.
    pub fn shared_vars_delete(&self, id: i64) -> Result<t::OkResult> {
        let existing = self.get_shared_var(id)?;
        let mut usage = self.usage_by_set(existing.workspace_config_set_id)?;
        let used = usage.remove(&id).unwrap_or_default();
        self.db.with(|q| q.delete_workspace_env_var(id))?;
        if let Ok(set) = self.get_shared_set(existing.workspace_config_set_id) {
            self.changed("sharedSet", &[set.workspace_id]);
        }
        self.changed("envVar", &apps_of(&used));
        Ok(ok())
    }

    /// Links an app config set to a shared set of its own workspace. The
    /// config set takes every variable of the shared set, now and later (see
    /// `mirror_shared_set`). Calling it with another shared set replaces the
    /// old shared rows. A shared key that an own variable already uses is a
    /// conflict unless `replace` is set.
    pub fn config_sets_link_shared(
        &self,
        config_set_id: i64,
        input: t::SharedLinkInput,
    ) -> Result<t::ConfigSet> {
        let set = self.db.with(|q| q.get_config_set_t(config_set_id))?;
        let app = self.db.with(|q| q.get_app_t(set.app_id))?;
        let shared = self.get_shared_set(input.shared_set_id)?;
        if shared.workspace_id != app.workspace_id {
            return Err(Error::invalid(
                "The shared config set belongs to another workspace",
            ));
        }
        let mut shared_vars = self.db.with(|q| q.list_workspace_env_vars(shared.id))?;
        shared_vars.sort_by(|a, b| a.key.cmp(&b.key));

        self.db.tx(|q| {
            if set.shared_set_id != Some(shared.id) {
                // A different source: its rows are replaced, not merged.
                q.delete_shared_env_vars_by_config_set(config_set_id)?;
                q.set_config_set_shared_set(Some(shared.id), config_set_id)?;
            }
            let current = q.list_env_vars_by_config_set(config_set_id)?;
            let mut linked = HashSet::new();
            let mut own = HashSet::new();
            for r in &current {
                match r.shared_var_id {
                    Some(v) => {
                        linked.insert(v);
                    }
                    None => {
                        own.insert(r.key.clone());
                    }
                }
            }
            let clashes: Vec<&str> = shared_vars
                .iter()
                .filter(|v| !linked.contains(&v.id) && own.contains(&v.key))
                .map(|v| v.key.as_str())
                .collect();
            if !clashes.is_empty() && !input.replace {
                return Err(errf!(
                    Conflict,
                    "This config set already has its own {}",
                    clashes.join(", ")
                )
                .into());
            }
            self.mirror_into(q, config_set_id, &shared_vars, true)?;
            Ok(())
        })?;
        self.changed("configSet", &[set.app_id]);
        self.changed("envVar", &[set.app_id]);
        self.changed("sharedSet", &[shared.workspace_id]);
        Ok(self.db.with(|q| q.get_config_set_t(config_set_id))?)
    }

    /// Stops a config set sharing. With `keep`, the shared variables stay as
    /// the app's own; otherwise they are deleted.
    pub fn config_sets_unlink_shared(
        &self,
        config_set_id: i64,
        keep: bool,
    ) -> Result<t::ConfigSet> {
        let set = self.db.with(|q| q.get_config_set_t(config_set_id))?;
        self.db.tx(|q| {
            if keep {
                q.detach_shared_env_vars_by_config_set(config_set_id)?;
            } else {
                q.delete_shared_env_vars_by_config_set(config_set_id)?;
            }
            q.set_config_set_shared_set(None, config_set_id)?;
            Ok(())
        })?;
        self.changed("configSet", &[set.app_id]);
        self.changed("envVar", &[set.app_id]);
        if let Some(sid) = set.shared_set_id
            && let Ok(Some(s)) = self.db.with(|q| q.get_workspace_config_set(sid))
        {
            self.changed("sharedSet", &[s.workspace_id]);
        }
        Ok(self.db.with(|q| q.get_config_set_t(config_set_id))?)
    }
}

#[cfg(test)]
mod tests;
