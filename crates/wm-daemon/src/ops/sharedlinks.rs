//! Keeps linked config sets in step with their shared set (port of
//! `sharedlinks.go`).

use std::collections::{HashMap, HashSet};

use wm_api::types as t;
use wm_db::models::{EnvVar, WorkspaceEnvVar};
use wm_db::queries::CreateSharedEnvVarParams;
use wm_db::{Q, Result as DbResult};

use super::{Ops, ok};

impl Ops {
    /// Makes every config set linked to the shared set carry a row for each of
    /// the set's variables. It is what keeps a link "to all variables":
    /// variables added later (by hand or by the set's script) reach the linked
    /// sets through it. A variable whose key an own variable already uses is
    /// skipped, unless `replace` is set, which drops the own variable in favour
    /// of the shared one. Returns the ids of the apps whose rows changed.
    pub(crate) fn mirror_shared_set(
        &self,
        q: &Q<'_>,
        shared_set_id: i64,
        replace: bool,
    ) -> DbResult<Vec<i64>> {
        let mut shared_vars = q.list_workspace_env_vars(shared_set_id)?;
        if shared_vars.is_empty() {
            return Ok(Vec::new());
        }
        shared_vars.sort_by(|a, b| a.key.cmp(&b.key));
        let set_ids = q.list_config_set_ids_linked_to_shared_set(shared_set_id)?;
        let mut apps = Vec::new();
        for set_id in set_ids {
            if self.mirror_into(q, set_id, &shared_vars, replace)? {
                let set = q
                    .get_config_set(set_id)?
                    .ok_or_else(|| wm_db::Error::msg("sql: no rows in result set"))?;
                apps.push(set.app_id);
            }
        }
        Ok(apps)
    }

    /// Adds the missing shared rows to one config set.
    pub(crate) fn mirror_into(
        &self,
        q: &Q<'_>,
        set_id: i64,
        shared_vars: &[WorkspaceEnvVar],
        replace: bool,
    ) -> DbResult<bool> {
        let current = q.list_env_vars_by_config_set(set_id)?;
        let mut linked = HashSet::new();
        let mut own: HashMap<String, EnvVar> = HashMap::new();
        for r in current {
            match r.shared_var_id {
                Some(v) => {
                    linked.insert(v);
                }
                None => {
                    own.insert(r.key.clone(), r);
                }
            }
        }
        let mut changed = false;
        for v in shared_vars {
            if linked.contains(&v.id) {
                continue;
            }
            if let Some(cur) = own.get(&v.key) {
                if !replace {
                    continue;
                }
                q.delete_env_var(cur.id)?;
            }
            q.create_shared_env_var(&CreateSharedEnvVarParams {
                config_set_id: set_id,
                key: v.key.clone(),
                value: v.value.clone(),
                private: v.private,
                options: v.options.clone(),
                selected: v.selected.clone(),
                shared_var_id: Some(v.id),
            })?;
            changed = true;
        }
        Ok(changed)
    }

    /// Brings every linked config set up to date with its shared set:
    /// variables that appeared in the shared set since the link (for example
    /// from its script) are added. It never runs a script. Variables the config
    /// set already defines itself are left alone.
    pub fn shared_links_refresh(&self) -> wm_api::Result<t::OkResult> {
        // One transaction for the whole pass: one commit, not one per row.
        let apps = self.db.tx(|q| {
            let mut apps = Vec::new();
            for id in q.list_linked_shared_set_ids()? {
                apps.extend(self.mirror_shared_set(q, id, false)?);
            }
            Ok(apps)
        })?;
        if !apps.is_empty() {
            self.changed("envVar", &apps);
        }
        Ok(ok())
    }
}
