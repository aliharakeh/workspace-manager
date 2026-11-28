//! Port of `repo_config_sets.go`.

use crate::db::Q;
use crate::error::{Error, Result};
use crate::models::ConfigSet;
use wm_api::types as t;

pub fn config_set_from(row: &ConfigSet) -> t::ConfigSet {
    t::ConfigSet {
        id: row.id,
        app_id: row.app_id,
        name: row.name.clone(),
        shared_set_id: row.shared_set_id,
        shared_set_name: None,
        created_at: row.created_at.clone(),
        updated_at: row.updated_at.clone(),
    }
}

impl Q<'_> {
    /// Converts a config set row and adds the name of the shared set it is
    /// linked to (left unset when that lookup fails, as in Go).
    fn named_config_set(&self, row: &ConfigSet) -> t::ConfigSet {
        let mut out = config_set_from(row);
        if let Some(id) = row.shared_set_id
            && let Ok(Some(s)) = self.get_workspace_config_set(id)
        {
            out.shared_set_name = Some(s.name);
        }
        out
    }

    pub fn set_active_config_set_t(&self, app_id: i64, config_set_id: i64) -> Result<t::App> {
        if self
            .set_active_config_set(Some(config_set_id), app_id)?
            .is_none()
        {
            return Err(Error::msg("App not found"));
        }
        self.get_app_t(app_id)
    }

    pub fn get_config_set_t(&self, id: i64) -> Result<t::ConfigSet> {
        let row = self
            .get_config_set(id)?
            .ok_or_else(|| Error::msg("Config set not found"))?;
        Ok(self.named_config_set(&row))
    }

    pub fn list_config_sets_by_app_t(&self, app_id: i64) -> Result<Vec<t::ConfigSet>> {
        Ok(self
            .list_config_sets_by_app(app_id)?
            .iter()
            .map(|r| self.named_config_set(r))
            .collect())
    }

    pub fn create_config_set_t(&self, app_id: i64, name: &str) -> Result<t::ConfigSet> {
        let row = self
            .create_config_set(app_id, name)
            .map_err(|e| e.or_unique("A config set with this name already exists"))?;
        Ok(config_set_from(&row))
    }

    pub fn update_config_set_t(&self, id: i64, name: &str) -> Result<t::ConfigSet> {
        match self.update_config_set(name, id) {
            Ok(Some(row)) => Ok(self.named_config_set(&row)),
            Ok(None) => Err(Error::msg("Config set not found")),
            Err(e) => Err(e.or_unique("A config set with this name already exists")),
        }
    }

    /// The app's active config set; repairs a missing or foreign one by
    /// activating the first set, creating "Default" when there is none.
    pub fn resolve_active(&self, app_id: i64) -> Result<t::ConfigSet> {
        let app = self
            .get_app(app_id)?
            .ok_or_else(|| Error::msg("App not found"))?;
        if let Some(active_id) = app.active_config_set_id
            && let Ok(Some(active)) = self.get_config_set(active_id)
            && active.app_id == app_id
        {
            return Ok(config_set_from(&active));
        }
        let mut existing = self.list_config_sets_by_app_t(app_id)?;
        if !existing.is_empty() {
            let first = existing.swap_remove(0);
            let _ = self.set_active_config_set(Some(first.id), app_id);
            return Ok(first);
        }
        let created = self.create_config_set_t(app_id, "Default")?;
        let _ = self.set_active_config_set(Some(created.id), app_id);
        Ok(created)
    }

    /// Loads a config set with its env vars, templates, and its dev, prod,
    /// build and setup configs (`None` where none was ever created).
    pub fn config_set_detail_t(&self, set: &t::ConfigSet) -> Result<t::ConfigSetDetail> {
        let env_vars = self.list_env_vars_t(set.id)?;
        let templates = self.list_templates_t(set.id)?;
        let dev_config = self.get_run_config_by_config_set_t(set.id, t::KIND_DEV)?;
        let prod_config = self.get_run_config_by_config_set_t(set.id, t::KIND_PROD)?;
        let build_config = self.get_run_config_by_config_set_t(set.id, t::KIND_BUILD)?;
        let setup_config = self.get_run_config_by_config_set_t(set.id, t::KIND_SETUP)?;
        let run_configs = self.list_run_configs_t(set.id)?;
        Ok(t::ConfigSetDetail {
            run_configs,
            config_set: set.clone(),
            env_vars,
            templates,
            dev_config,
            prod_config,
            build_config,
            setup_config,
        })
    }
}
