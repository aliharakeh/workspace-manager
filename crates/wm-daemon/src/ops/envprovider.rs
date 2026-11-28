//! Env providers: get, save and syncing script output (port of the
//! `EnvProviderGet`/`EnvProviderSave`/`syncProviderVars` part of
//! `envprovider.go`; run and stop belong to the runner owner).

use std::collections::{BTreeMap, HashMap};

use wm_api::types as t;
use wm_api::{Error, Result};

use super::config::no_rows;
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
    #[allow(dead_code)] // used by env_provider_run once services land
    pub(crate) fn sync_provider_vars(
        &self,
        shared: bool,
        id: i64,
        values: &HashMap<String, String>,
    ) -> Result<()> {
        let mut keys: Vec<&String> = values.keys().filter(|k| !k.trim().is_empty()).collect();
        keys.sort();
        if shared {
            let rows = self.db.with(|q| q.list_workspace_env_vars(id))?;
            let by_key: BTreeMap<&str, &wm_db::models::WorkspaceEnvVar> =
                rows.iter().map(|r| (r.key.as_str(), r)).collect();
            for k in &keys {
                let v = &values[*k];
                if let Some(cur) = by_key.get(k.as_str()) {
                    if &cur.value != v {
                        self.shared_vars_update(
                            cur.id,
                            t::EnvVarUpdateInput {
                                value: Some(v.clone()),
                                ..Default::default()
                            },
                        )?;
                    }
                    continue;
                }
                self.shared_vars_create(
                    id,
                    t::EnvVarCreateInput {
                        key: (*k).clone(),
                        value: Some(v.clone()),
                        private: Some(true),
                        ..Default::default()
                    },
                )?;
            }
            // Script output wins over manual variables of the same name in
            // linked app config sets too: their own rows get the new value.
            let linked = self
                .db
                .with(|q| q.list_config_set_ids_linked_to_shared_set(id))?;
            for set_id in linked {
                let own = self.db.with(|q| q.list_env_vars_by_config_set(set_id))?;
                for r in own {
                    let Some(v) = values.get(&r.key) else {
                        continue;
                    };
                    if r.shared_var_id.is_some() || &r.value == v {
                        continue;
                    }
                    self.env_vars_update(
                        r.id,
                        t::EnvVarUpdateInput {
                            value: Some(v.clone()),
                            ..Default::default()
                        },
                    )?;
                }
            }
            if let Ok(s) = self.get_shared_set(id) {
                self.changed("sharedSet", &[s.workspace_id]);
            }
            return Ok(());
        }
        let set = self
            .db
            .with(|q| q.get_config_set(id))?
            .ok_or_else(no_rows)?;
        let rows = self.db.with(|q| q.list_env_vars_by_config_set(id))?;
        let by_key: BTreeMap<&str, &wm_db::models::EnvVar> =
            rows.iter().map(|r| (r.key.as_str(), r)).collect();
        for k in &keys {
            let v = &values[*k];
            if let Some(cur) = by_key.get(k.as_str()) {
                // Rows mirroring a shared variable are read-only here.
                if cur.shared_var_id.is_none() && &cur.value != v {
                    self.env_vars_update(
                        cur.id,
                        t::EnvVarUpdateInput {
                            value: Some(v.clone()),
                            ..Default::default()
                        },
                    )?;
                }
                continue;
            }
            self.env_vars_create(
                set.app_id,
                id,
                t::EnvVarCreateInput {
                    key: (*k).clone(),
                    value: Some(v.clone()),
                    private: Some(true),
                    ..Default::default()
                },
            )?;
        }
        Ok(())
    }
}
