//! Read-only helpers for handlers (port of `readonly.go`).

use wm_api::Result;
use wm_api::types as t;
use wm_api::util::packagescripts::read_package_scripts;

use super::Ops;

impl Ops {
    /// One env var, so handlers can check whether it is visible to the calling
    /// client.
    pub fn get_env_var_by_id(&self, id: i64) -> Result<t::EnvVar> {
        let row = self
            .db
            .with(|q| q.get_env_var(id))?
            .ok_or_else(super::config::no_rows)?;
        Ok(wm_db::env_var_from(&row))
    }

    /// One template, for the same reason.
    pub fn get_template_by_id(&self, id: i64) -> Result<t::Template> {
        let row = self
            .db
            .with(|q| q.get_template(id))?
            .ok_or_else(super::config::no_rows)?;
        Ok(wm_db::repo::misc::template_from(&row))
    }

    pub fn package_scripts_list(&self, app_id: i64) -> Result<t::PackageScripts> {
        let app = self.db.with(|q| q.get_app_t(app_id))?;
        Ok(read_package_scripts(std::path::Path::new(
            &app.project_path,
        )))
    }
}
