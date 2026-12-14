//! Config sets, env vars and templates (port of `config.go`).

use wm_api::types as t;
use wm_api::{Error, Result};
use wm_db::models::{EnvVar, Template};
use wm_db::queries::{
    CreateEnvVarParams, CreateTemplateParams, UpdateEnvVarParams, UpdateTemplateParams,
};
use wm_db::{bool_int, env_store, has_any_part, normalize_env_options};

use super::envfields::{has_option_label, merge_env_update};
use super::{Ops, ok};

/// Go's `sql.ErrNoRows` as plain error text (what an update that matched no
/// row reports there).
pub(crate) fn no_rows() -> wm_db::Error {
    wm_db::Error::msg("sql: no rows in result set")
}

impl Ops {
    pub fn config_sets_list(&self, app_id: i64) -> Result<Vec<t::ConfigSet>> {
        Ok(self.db.with(|q| {
            q.get_app_t(app_id)?;
            q.list_config_sets_by_app_t(app_id)
        })?)
    }

    /// The app a config set belongs to, 0 when it cannot be read: a changed
    /// event then carries no id and clients reload the entity.
    pub(crate) fn app_for_config_set(&self, set_id: i64) -> i64 {
        self.db
            .with(|q| q.get_config_set_t(set_id))
            .map(|s| s.app_id)
            .unwrap_or(0)
    }

    pub fn config_sets_get_detail(&self, id: i64) -> Result<t::ConfigSetDetail> {
        Ok(self.db.with(|q| {
            let set = q.get_config_set_t(id)?;
            q.config_set_detail_t(&set)
        })?)
    }

    pub fn config_sets_create(
        &self,
        app_id: i64,
        body: t::ConfigSetCreateInput,
    ) -> Result<t::ConfigSet> {
        self.db.with(|q| q.get_app_t(app_id))?;
        let name = body.name.trim().to_string();
        if name.is_empty() {
            return Err(Error::failed("name is required"));
        }
        if body.copy_from_id.is_some() && !has_any_part(body.parts.as_ref()) {
            return Err(Error::failed("Select at least one part to copy"));
        }
        if let Some(src) = body.copy_from_id {
            match self.db.with(|q| q.get_config_set_t(src)) {
                Ok(s) if s.app_id == app_id => {}
                _ => {
                    return Err(Error::failed(
                        "copy_from_id must be a config set on this app",
                    ));
                }
            }
        }
        // One transaction: the new set, its copied rows and the activation
        // commit together (a failed copy leaves no empty set behind).
        let set = self.db.tx(|q| {
            let set = q.create_config_set_t(app_id, &name)?;
            if let Some(src) = body.copy_from_id {
                q.copy_from(src, set.id, body.parts.as_ref())?;
            }
            if body.activate.unwrap_or(true) {
                let _ = q.set_active_config_set_t(app_id, set.id);
            }
            Ok(set)
        })?;
        self.changed("configSet", &[app_id]);
        Ok(set)
    }

    pub fn config_sets_update(
        &self,
        id: i64,
        body: t::ConfigSetUpdateInput,
    ) -> Result<t::ConfigSet> {
        let name = body.name.trim().to_string();
        if name.is_empty() {
            return Err(Error::failed("name is required"));
        }
        let set = self.db.with(|q| q.update_config_set_t(id, &name))?;
        self.changed("configSet", &[set.app_id]);
        Ok(set)
    }

    pub fn config_sets_delete(&self, id: i64) -> Result<t::OkResult> {
        let set = self.db.with(|q| q.get_config_set_t(id))?;
        let siblings = self.db.with(|q| q.list_config_sets_by_app_t(set.app_id))?;
        if siblings.len() <= 1 {
            return Err(Error::failed("Cannot delete the last config set"));
        }
        let app = self.db.with(|q| q.get_app_t(set.app_id)).ok();
        self.db.with(|q| q.delete_config_set(id))?;
        if app.is_some_and(|a| a.active_config_set_id == Some(id))
            && let Ok(next) = self.db.with(|q| q.list_config_sets_by_app_t(set.app_id))
            && let Some(first) = next.first()
        {
            let _ = self
                .db
                .with(|q| q.set_active_config_set_t(set.app_id, first.id));
        }
        self.changed("configSet", &[set.app_id]);
        Ok(ok())
    }

    pub fn config_sets_activate(&self, id: i64) -> Result<t::ConfigSetActivateResult> {
        let set = self.db.with(|q| q.get_config_set_t(id))?;
        let app = self
            .db
            .with(|q| q.set_active_config_set_t(set.app_id, set.id))?;
        self.changed("configSet", &[set.app_id]);
        Ok(t::ConfigSetActivateResult {
            id: set.id,
            app_id: set.app_id,
            name: set.name,
            app,
        })
    }

    pub fn config_sets_copy_from(
        &self,
        id: i64,
        source_id: i64,
        parts: Option<&t::CopyParts>,
    ) -> Result<t::ConfigSet> {
        let target = self.db.with(|q| q.get_config_set_t(id))?;
        if !has_any_part(parts) {
            return Err(Error::failed("Select at least one part to copy"));
        }
        match self.db.with(|q| q.get_config_set_t(source_id)) {
            Ok(s) if s.app_id == target.app_id => {}
            _ => {
                return Err(Error::failed(
                    "source_id must be a config set on the same app",
                ));
            }
        }
        self.db.tx(|q| q.copy_from(source_id, id, parts))?;
        self.changed("configSet", &[target.app_id]);
        Ok(self.db.with(|q| q.get_config_set_t(id))?)
    }

    /// The config set an operation works on: the given one (which must belong
    /// to the app), or the app's active set when `set_id` is 0.
    pub(crate) fn target_set(&self, app_id: i64, set_id: i64) -> Result<t::ConfigSet> {
        if set_id == 0 {
            return Ok(self.db.with(|q| q.resolve_active(app_id))?);
        }
        match self.db.with(|q| q.get_config_set_t(set_id)) {
            Ok(s) if s.app_id == app_id => Ok(s),
            _ => Err(Error::failed("config set must belong to this app")),
        }
    }

    pub fn env_vars_list(&self, app_id: i64, set_id: i64) -> Result<Vec<t::EnvVar>> {
        self.db.with(|q| q.get_app_t(app_id))?;
        let set = self.target_set(app_id, set_id)?;
        Ok(self.db.with(|q| q.list_env_vars_t(set.id))?)
    }

    pub fn env_vars_create(
        &self,
        app_id: i64,
        set_id: i64,
        body: t::EnvVarCreateInput,
    ) -> Result<t::EnvVar> {
        self.db.with(|q| q.get_app_t(app_id))?;
        let key = body.key.trim().to_string();
        if key.is_empty() {
            return Err(Error::failed("key is required"));
        }
        let set = self.target_set(app_id, set_id)?;
        let value = body.value.clone().unwrap_or_default();
        let private = body.private.unwrap_or(false);
        let opts = match &body.options {
            Some(o) => normalize_env_options(o)?,
            None => Vec::new(),
        };
        let selected = body.selected.clone().unwrap_or_default();
        if !selected.is_empty() && !has_option_label(&opts, &selected) {
            return Err(Error::failed(format!(
                "selected {selected:?} is not one of the options"
            )));
        }
        let (value, options, selected) = env_store(&value, &opts, &selected)?;
        let row = self.db.with(|q| {
            q.create_env_var(&CreateEnvVarParams {
                config_set_id: set.id,
                key,
                value,
                private: bool_int(private),
                options,
                selected,
            })
            .map_err(|e| e.or_unique("Env var key already exists for this config set"))
        })?;
        self.changed("envVar", &[app_id]);
        Ok(wm_db::env_var_from(&row))
    }

    pub fn env_vars_update(&self, id: i64, body: t::EnvVarUpdateInput) -> Result<t::EnvVar> {
        let existing: EnvVar = self
            .db
            .with(|q| q.get_env_var(id))
            .ok()
            .flatten()
            .ok_or_else(|| Error::failed("Env var not found"))?;
        if existing.shared_var_id.is_some() {
            return Err(Error::invalid(format!(
                "{} is shared from the workspace: edit it in the workspace's shared config",
                existing.key
            )));
        }
        let f = merge_env_update(&wm_db::env_var_from(&existing), &body)?;
        let row = self.db.with(|q| {
            q.update_env_var(&UpdateEnvVarParams {
                key: f.key,
                value: f.value,
                private: bool_int(f.private),
                options: f.options,
                selected: f.selected,
                id,
            })
            .map_err(|e| e.or_unique("Env var key already exists for this config set"))?
            .ok_or_else(no_rows)
        })?;
        self.changed("envVar", &[self.app_for_config_set(existing.config_set_id)]);
        Ok(wm_db::env_var_from(&row))
    }

    pub fn env_vars_delete(&self, id: i64) -> Result<t::OkResult> {
        let existing: EnvVar = self
            .db
            .with(|q| q.get_env_var(id))
            .ok()
            .flatten()
            .ok_or_else(|| Error::failed("Env var not found"))?;
        if existing.shared_var_id.is_some() {
            return Err(Error::invalid(format!(
                "{} is shared from the workspace: unlink the config set or edit it in the workspace's shared config",
                existing.key
            )));
        }
        self.db.with(|q| q.delete_env_var(id))?;
        self.changed("envVar", &[self.app_for_config_set(existing.config_set_id)]);
        Ok(ok())
    }

    pub fn templates_list(&self, app_id: i64, set_id: i64) -> Result<Vec<t::Template>> {
        self.db.with(|q| q.get_app_t(app_id))?;
        let set = self.target_set(app_id, set_id)?;
        Ok(self.db.with(|q| q.list_templates_t(set.id))?)
    }

    pub fn templates_create(
        &self,
        app_id: i64,
        set_id: i64,
        body: t::TemplateCreateInput,
    ) -> Result<t::Template> {
        self.db.with(|q| q.get_app_t(app_id))?;
        let path = body.file_path.trim().replace('\\', "/");
        if path.is_empty() {
            return Err(Error::failed("file_path is required"));
        }
        let set = self.target_set(app_id, set_id)?;
        let row = self.db.with(|q| {
            q.create_template(&CreateTemplateParams {
                config_set_id: set.id,
                file_path: path,
                content: body.content.clone().unwrap_or_default(),
                private: bool_int(body.private.unwrap_or(false)),
            })
            .map_err(|e| e.or_unique("Template for this file already exists"))
        })?;
        self.changed("template", &[app_id]);
        Ok(wm_db::repo::misc::template_from(&row))
    }

    pub fn templates_update(&self, id: i64, body: t::TemplateUpdateInput) -> Result<t::Template> {
        let existing: Template = self
            .db
            .with(|q| q.get_template(id))
            .ok()
            .flatten()
            .ok_or_else(|| Error::failed("Template not found"))?;
        let mut path = existing.file_path.clone();
        let mut content = existing.content.clone();
        let mut private = existing.private != 0;
        if let Some(p) = &body.file_path {
            path = p.trim().replace('\\', "/");
            if path.is_empty() {
                return Err(Error::failed("file_path cannot be empty"));
            }
        }
        if let Some(c) = &body.content {
            content = c.clone();
        }
        if let Some(p) = body.private {
            private = p;
        }
        let row = self.db.with(|q| {
            q.update_template(&UpdateTemplateParams {
                file_path: path,
                content,
                private: bool_int(private),
                id,
            })
            .map_err(|e| e.or_unique("Template for this file already exists"))?
            .ok_or_else(no_rows)
        })?;
        self.changed(
            "template",
            &[self.app_for_config_set(existing.config_set_id)],
        );
        Ok(wm_db::repo::misc::template_from(&row))
    }

    pub fn templates_delete(&self, id: i64) -> Result<t::OkResult> {
        let existing: Template = self
            .db
            .with(|q| q.get_template(id))
            .ok()
            .flatten()
            .ok_or_else(|| Error::failed("Template not found"))?;
        self.db.with(|q| q.delete_template(id))?;
        self.changed(
            "template",
            &[self.app_for_config_set(existing.config_set_id)],
        );
        Ok(ok())
    }
}
