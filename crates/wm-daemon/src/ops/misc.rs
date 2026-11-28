//! Ports, ready-URL patterns, settings, files and blueprints (port of
//! `misc.go`).

use std::collections::HashMap;

use wm_api::types as t;
use wm_api::util::fs::{read_project_file, validate_project_path};
use wm_api::{Error, Result};
use wm_db::normalize_flags;

use super::{Ops, ok, svc};

fn ready_url_result(row: wm_db::models::ReadyUrlPattern) -> t::ReadyUrlPattern {
    wm_db::repo::misc::ready_url_from(row)
}

impl Ops {
    pub fn ports_list(&self) -> Result<t::PortsListResult> {
        let procs =
            wm_native::list_listening_processes().map_err(|e| Error::failed(e.to_string()))?;
        Ok(t::PortsListResult {
            min: wm_native::USER_PORT_MIN,
            max: wm_native::USER_PORT_MAX,
            processes: procs
                .into_iter()
                .map(|p| t::ListeningProcess {
                    port: p.port,
                    pid: p.pid,
                    name: p.name,
                })
                .collect(),
        })
    }

    pub fn ports_kill(&self, pid: i64) -> Result<t::PortsKillResult> {
        wm_native::kill_pid(pid).map_err(|e| Error::failed(e.to_string()))?;
        Ok(t::PortsKillResult { ok: true, pid })
    }

    pub fn ready_url_patterns_list(&self) -> Result<Vec<t::ReadyUrlPattern>> {
        Ok(self.db.with(|q| q.list_ready_url_patterns_t())?)
    }

    pub fn ready_url_patterns_create(
        &self,
        body: t::ReadyUrlPatternCreateInput,
    ) -> Result<t::ReadyUrlPattern> {
        let label = body.label.trim().to_string();
        let pattern = body.pattern.trim().to_string();
        if label.is_empty() {
            return Err(Error::failed("label is required"));
        }
        if pattern.is_empty() {
            return Err(Error::failed("pattern is required"));
        }
        let flags = body.flags.unwrap_or_else(|| "i".to_string());
        let normalized = normalize_flags(&flags)?;
        svc::validate_ready_url_pattern(&pattern, &normalized).map_err(Error::failed)?;
        let row = self
            .db
            .with(|q| q.create_ready_url_pattern_user(&label, &pattern, &normalized))?;
        svc::invalidate_ready_url_patterns_cache();
        self.changed("readyUrlPattern", &[row.id]);
        Ok(ready_url_result(row))
    }

    pub fn ready_url_patterns_update(
        &self,
        id: i64,
        body: t::ReadyUrlPatternUpdateInput,
    ) -> Result<t::ReadyUrlPattern> {
        let existing = self
            .db
            .with(|q| q.get_ready_url_pattern(id))
            .ok()
            .flatten()
            .ok_or_else(|| Error::failed("Pattern not found"))?;
        let (mut label, mut pattern, mut flags) =
            (existing.label, existing.pattern, existing.flags);
        if let Some(l) = &body.label {
            label = l.trim().to_string();
        }
        if let Some(p) = &body.pattern {
            pattern = p.trim().to_string();
        }
        if let Some(f) = &body.flags {
            flags = normalize_flags(f)?;
        }
        if label.is_empty() {
            return Err(Error::failed("label cannot be empty"));
        }
        if pattern.is_empty() {
            return Err(Error::failed("pattern cannot be empty"));
        }
        svc::validate_ready_url_pattern(&pattern, &flags).map_err(Error::failed)?;
        let row = self
            .db
            .with(|q| q.update_ready_url_pattern(&label, &pattern, &flags, id))?
            .ok_or_else(|| Error::failed(no_rows_message()))?;
        svc::invalidate_ready_url_patterns_cache();
        self.changed("readyUrlPattern", &[row.id]);
        Ok(ready_url_result(row))
    }

    pub fn ready_url_patterns_delete(&self, id: i64) -> Result<t::OkResult> {
        let n = self.db.with(|q| q.delete_ready_url_pattern(id))?;
        if n == 0 {
            return Err(Error::failed("Pattern not found"));
        }
        svc::invalidate_ready_url_patterns_cache();
        self.changed("readyUrlPattern", &[id]);
        Ok(ok())
    }

    pub fn settings_get(&self) -> Result<HashMap<String, String>> {
        Ok(self.db.with(|q| q.settings_map())?)
    }

    pub fn settings_set(&self, key: &str, value: &str) -> Result<HashMap<String, String>> {
        let key = key.trim();
        if key.is_empty() {
            return Err(Error::failed("key is required"));
        }
        self.db.with(|q| q.upsert_setting(key, value))?;
        self.changed("settings", &[]);
        Ok(self.db.with(|q| q.settings_map())?)
    }

    pub fn fs_validate_path(&self, path: &str) -> Result<t::ValidatePathResult> {
        if path.is_empty() {
            return Err(Error::failed("path is required"));
        }
        Ok(match validate_project_path(path) {
            Ok(resolved) => t::ValidatePathResult {
                ok: true,
                path: resolved.to_string_lossy().into_owned(),
                error: String::new(),
            },
            Err(msg) => t::ValidatePathResult {
                ok: false,
                path: String::new(),
                error: msg,
            },
        })
    }

    pub fn fs_read_app_file(&self, app_id: i64, path: &str) -> Result<t::ReadAppFileResult> {
        let app = self.db.with(|q| q.get_app_t(app_id))?;
        if path.trim().is_empty() {
            return Err(Error::failed("path is required"));
        }
        let (content, rel) = read_project_file(std::path::Path::new(&app.project_path), path)
            .map_err(Error::failed)?;
        Ok(t::ReadAppFileResult {
            ok: true,
            content,
            relative_path: rel,
        })
    }

    pub fn blueprints_list(&self) -> Result<Vec<t::Blueprint>> {
        Ok(self.db.with(|q| q.list_blueprints_t())?)
    }

    pub fn blueprints_create(&self, body: t::BlueprintInput) -> Result<t::Blueprint> {
        let bp = self.db.with(|q| q.create_blueprint_t(body))?;
        self.changed("blueprint", &[bp.id]);
        Ok(bp)
    }

    pub fn blueprints_update(&self, id: i64, body: t::BlueprintInput) -> Result<t::Blueprint> {
        let bp = self.db.with(|q| q.update_blueprint_t(id, body))?;
        self.changed("blueprint", &[bp.id]);
        Ok(bp)
    }

    pub fn blueprints_delete(&self, id: i64) -> Result<t::OkResult> {
        let n = self.db.with(|q| q.delete_blueprint(id))?;
        if n == 0 {
            return Err(Error::failed("Blueprint not found"));
        }
        self.changed("blueprint", &[id]);
        Ok(ok())
    }
}

fn no_rows_message() -> &'static str {
    "sql: no rows in result set"
}
