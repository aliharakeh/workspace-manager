//! Env providers: get, save and syncing script output (port of the
//! `EnvProviderGet`/`EnvProviderSave`/`syncProviderVars` part of
//! `envprovider.go`; run and stop belong to the runner owner).

use std::collections::{BTreeMap, HashMap, HashSet};

use wm_api::types as t;
use wm_api::{Error, Result};

use wm_db::bool_int;
use wm_db::queries::{
    CreateEnvVarParams, CreateWorkspaceEnvVarParams, PropagateSharedEnvVarParams,
    UpdateEnvVarParams, UpdateWorkspaceEnvVarParams,
};

use super::config::no_rows;
use super::envfields::{merge_env_update, new_env_fields};
use super::shared::shared_var_as_env;
use super::{Ops, ok};

impl Ops {
    pub fn env_provider_get(&self, shared: bool, id: i64) -> Result<t::EnvProvider> {
        self.db
            .with(|q| {
                if shared {
                    q.get_workspace_config_set(id)?.ok_or_else(no_rows)?;
                } else {
                    q.get_config_set(id)?.ok_or_else(no_rows)?;
                }
                q.env_provider(shared, id)
            })
            .map_err(Into::into)
    }

    pub fn env_provider_save(
        &self,
        shared: bool,
        id: i64,
        mut p: t::EnvProvider,
    ) -> Result<t::OkResult> {
        self.env_provider_get(shared, id)?;
        p.command = p.command.trim().to_string();
        if p.timeout == 0 {
            p.timeout = 30;
        }
        if !(1..=600).contains(&p.timeout) {
            return Err(Error::failed("Timeout must be between 1 and 600 seconds"));
        }
        self.db.with(|q| q.save_env_provider(shared, id, &p))?;
        if shared {
            let ws = self
                .db
                .with(|q| q.get_workspace_config_set(id))
                .ok()
                .flatten()
                .map(|s| s.workspace_id)
                .unwrap_or(0);
            self.changed("sharedSet", &[ws]);
            self.changed("envVar", &[]);
        } else {
            let app = self
                .db
                .with(|q| q.get_config_set(id))
                .ok()
                .flatten()
                .map(|s| s.app_id)
                .unwrap_or(0);
            self.changed("envVar", &[app]);
        }
        Ok(ok())
    }

    /// Saves script output as variables of the set, so they are listed and
    /// (for a shared set) can be linked into apps. Existing variables get the
    /// new value (their private flag is kept); new ones are created private so
    /// generated values stay hidden from agents. Nothing is ever deleted.
    ///
    /// Every key is written in one transaction; a shared set is mirrored into
    /// its linked config sets once, and each entity is announced once after
    /// the commit, with the union of the ids it touched.
    pub(crate) fn sync_provider_vars(
        &self,
        shared: bool,
        id: i64,
        values: &HashMap<String, String>,
    ) -> Result<()> {
        let mut keys: Vec<&String> = values.keys().filter(|k| !k.trim().is_empty()).collect();
        keys.sort();
        let value_update = |v: &String| t::EnvVarUpdateInput {
            value: Some(v.clone()),
            ..Default::default()
        };
        let private_create = |k: &String, v: &String| t::EnvVarCreateInput {
            key: k.clone(),
            value: Some(v.clone()),
            private: Some(true),
            ..Default::default()
        };
        if shared {
            let set = self.get_shared_set(id)?;
            let (wrote, apps) = self.db.tx(|q| {
                let rows = q.list_workspace_env_vars(id)?;
                let by_key: BTreeMap<&str, &wm_db::models::WorkspaceEnvVar> =
                    rows.iter().map(|r| (r.key.as_str(), r)).collect();
                let mut wrote = false;
                let mut updated: HashSet<i64> = HashSet::new();
                let mut created = false;
                for k in &keys {
                    let v = &values[*k];
                    if let Some(cur) = by_key.get(k.as_str()) {
                        if &cur.value != v {
                            let f = merge_env_update(&shared_var_as_env(cur), &value_update(v))?;
                            q.update_workspace_env_var(&UpdateWorkspaceEnvVarParams {
                                key: f.key.clone(),
                                value: f.value.clone(),
                                private: bool_int(f.private),
                                options: f.options.clone(),
                                selected: f.selected.clone(),
                                id: cur.id,
                            })
                            .map_err(|e| {
                                e.or_unique("Variable key already exists in this shared config set")
                            })?
                            .ok_or_else(no_rows)?;
                            q.propagate_shared_env_var(&PropagateSharedEnvVarParams {
                                key: f.key,
                                value: f.value,
                                private: bool_int(f.private),
                                options: f.options,
                                selected: f.selected,
                                shared_var_id: cur.id,
                            })?;
                            updated.insert(cur.id);
                            wrote = true;
                        }
                        continue;
                    }
                    let f = new_env_fields(&private_create(k, v))?;
                    q.create_workspace_env_var(&CreateWorkspaceEnvVarParams {
                        workspace_config_set_id: id,
                        key: f.key,
                        value: f.value,
                        private: bool_int(f.private),
                        options: f.options,
                        selected: f.selected,
                    })
                    .map_err(|e| {
                        e.or_unique("Variable key already exists in this shared config set")
                    })?;
                    created = true;
                    wrote = true;
                }
                let mut apps: Vec<i64> = Vec::new();
                if !updated.is_empty() {
                    for u in q.list_shared_usage_by_set(id)? {
                        if u.shared_var_id.is_some_and(|v| updated.contains(&v)) {
                            apps.push(u.app_id);
                        }
                    }
                }
                // Every config set linked to this one takes the new variables.
                if created {
                    apps.extend(self.mirror_shared_set(q, id, false)?);
                }
                // Script output wins over manual variables of the same name in
                // linked app config sets too: their own rows get the new value.
                for set_id in q.list_config_set_ids_linked_to_shared_set(id)? {
                    let mut app_id = None;
                    for r in q.list_env_vars_by_config_set(set_id)? {
                        let Some(v) = values.get(&r.key) else {
                            continue;
                        };
                        if r.shared_var_id.is_some() || &r.value == v {
                            continue;
                        }
                        update_own_var(q, &r, &value_update(v))?;
                        if app_id.is_none() {
                            app_id = Some(q.get_config_set(set_id)?.ok_or_else(no_rows)?.app_id);
                        }
                        wrote = true;
                    }
                    apps.extend(app_id);
                }
                Ok((wrote, dedup(apps)))
            })?;
            self.changed("sharedSet", &[set.workspace_id]);
            if wrote {
                self.changed("envVar", &apps);
            }
            return Ok(());
        }
        let set = self
            .db
            .with(|q| q.get_config_set(id))?
            .ok_or_else(no_rows)?;
        let wrote = self.db.tx(|q| {
            let rows = q.list_env_vars_by_config_set(id)?;
            let by_key: BTreeMap<&str, &wm_db::models::EnvVar> =
                rows.iter().map(|r| (r.key.as_str(), r)).collect();
            let mut wrote = false;
            for k in &keys {
                let v = &values[*k];
                if let Some(cur) = by_key.get(k.as_str()) {
                    // Rows mirroring a shared variable are read-only here.
                    if cur.shared_var_id.is_none() && &cur.value != v {
                        update_own_var(q, cur, &value_update(v))?;
                        wrote = true;
                    }
                    continue;
                }
                let f = new_env_fields(&private_create(k, v))?;
                q.create_env_var(&CreateEnvVarParams {
                    config_set_id: id,
                    key: f.key,
                    value: f.value,
                    private: bool_int(f.private),
                    options: f.options,
                    selected: f.selected,
                })
                .map_err(|e| e.or_unique("Env var key already exists for this config set"))?;
                wrote = true;
            }
            Ok(wrote)
        })?;
        if wrote {
            self.changed("envVar", &[set.app_id]);
        }
        Ok(())
    }
}

/// `env_vars_update` with only a value, on a row read in the same transaction.
fn update_own_var(
    q: &wm_db::Q<'_>,
    cur: &wm_db::models::EnvVar,
    body: &t::EnvVarUpdateInput,
) -> wm_db::Result<()> {
    let f = merge_env_update(&wm_db::env_var_from(cur), body)?;
    q.update_env_var(&UpdateEnvVarParams {
        key: f.key,
        value: f.value,
        private: bool_int(f.private),
        options: f.options,
        selected: f.selected,
        id: cur.id,
    })
    .map_err(|e| e.or_unique("Env var key already exists for this config set"))?
    .ok_or_else(no_rows)?;
    Ok(())
}

/// The distinct ids, in first-seen order.
fn dedup(ids: Vec<i64>) -> Vec<i64> {
    let mut seen = HashSet::new();
    ids.into_iter().filter(|i| seen.insert(*i)).collect()
}
