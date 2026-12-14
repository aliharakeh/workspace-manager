//! Importing a `.env` or YAML file into a config set (port of `envimport.go`).

use std::path::Path;

use wm_api::types as t;
use wm_api::util::fs::{abs, to_project_relative};
use wm_api::util::import::detect_import_format;
use wm_api::{Error, Result};
use wm_db::bool_int;
use wm_db::queries::{CreateTemplateParams, UpdateTemplateParams};

use super::Ops;
use super::apps::project_path;

impl Ops {
    /// Imports a .env or YAML file into the app's config set, and stores a
    /// matching template. `path` must be inside the app's project folder: the
    /// GUI gets it from its file picker and every caller is validated here.
    pub fn env_vars_import(
        &self,
        app_id: i64,
        set_id: i64,
        path: &str,
    ) -> Result<t::ImportEnvResult> {
        let app = self.db.with(|q| q.get_app_t(app_id))?;
        let resolved = project_path(&app.project_path)?;
        let abs_path = abs(Path::new(path.trim())).map_err(Error::failed)?;
        if to_project_relative(&resolved, &abs_path).is_none() {
            return Err(Error::failed(
                "Selected file must be inside the app project directory",
            ));
        }
        let content = std::fs::read(&abs_path)
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .map_err(|_| Error::failed("Failed to read selected file"))?;
        let base = abs_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let Some(format) = detect_import_format(&base) else {
            return Err(Error::failed(format!("Unsupported file format: {base}")));
        };
        let entries = format.parse(&content).map_err(Error::failed)?;
        let set = self.target_set(app_id, set_id)?;
        let mut result = t::ImportEnvResult {
            path: abs_path.to_string_lossy().into_owned(),
            format: format.label.to_string(),
            imported: entries.len() as i64,
            ..Default::default()
        };
        let rel = to_project_relative(&resolved, &abs_path).unwrap_or(base);
        let tpl_content = format.to_template(&content).ok();
        // One transaction for every upsert and the template: one commit, and
        // the import lands whole. A failing entry is skipped, as before.
        let (vars, template) = self.db.tx(|q| {
            for e in &entries {
                let _ = q.atomic(|q| q.upsert_env_var_by_key(set.id, &e.key, &e.value, false));
            }
            let vars = q.list_env_vars_t(set.id)?;
            let Some(tpl_content) = tpl_content else {
                return Ok((vars, None));
            };
            let template = match q.get_template_by_path(set.id, &rel) {
                Ok(Some(existing)) => {
                    let row = q
                        .update_template(&UpdateTemplateParams {
                            file_path: existing.file_path.clone(),
                            content: tpl_content,
                            private: existing.private,
                            id: existing.id,
                        })
                        .ok()
                        .flatten();
                    Some(t::ImportTemplateResult {
                        id: row.map(|r| r.id).unwrap_or(0),
                        file_path: rel.clone(),
                        created: false,
                    })
                }
                _ => q
                    .create_template(&CreateTemplateParams {
                        config_set_id: set.id,
                        file_path: rel.clone(),
                        content: tpl_content,
                        private: bool_int(false),
                    })
                    .ok()
                    .map(|row| t::ImportTemplateResult {
                        id: row.id,
                        file_path: rel.clone(),
                        created: true,
                    }),
            };
            Ok((vars, template))
        })?;
        result.vars = vars;
        result.template = template;
        self.changed("envVar", &[app_id]);
        self.changed("template", &[app_id]);
        Ok(result)
    }
}
