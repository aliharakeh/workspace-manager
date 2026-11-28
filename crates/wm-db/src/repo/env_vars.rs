//! Port of `repo_env_vars.go` and `repo_envprovider.go`.

use crate::db::{Q, bool_int};
use crate::error::{Error, Result};
use crate::gojson;
use crate::models::EnvVar;
use crate::queries::{CreateEnvVarParams, UpdateEnvVarParams};
use std::collections::{BTreeMap, HashMap};
use wm_api::types as t;

pub fn env_var_from(row: &EnvVar) -> t::EnvVar {
    t::EnvVar {
        id: row.id,
        config_set_id: row.config_set_id,
        key: row.key.clone(),
        value: row.value.clone(),
        private: row.private != 0,
        options: decode_env_options(&row.options),
        selected: row.selected.clone(),
        shared_var_id: row.shared_var_id,
        created_at: row.created_at.clone(),
        updated_at: row.updated_at.clone(),
    }
}

/// Parses the `options` column; anything unparsable is no options.
pub fn decode_env_options(s: &str) -> Vec<t::EnvVarOption> {
    if s.is_empty() {
        return Vec::new();
    }
    serde_json::from_str::<Option<Vec<t::EnvVarOption>>>(s)
        .ok()
        .flatten()
        .unwrap_or_default()
}

/// Trims labels and rejects empty or repeated ones.
pub fn normalize_env_options(opts: &[t::EnvVarOption]) -> Result<Vec<t::EnvVarOption>> {
    let mut out = Vec::with_capacity(opts.len());
    let mut seen = std::collections::HashSet::new();
    for o in opts {
        let label = o.label.trim().to_string();
        if label.is_empty() {
            return Err(Error::msg("option label is required"));
        }
        if !seen.insert(label.clone()) {
            return Err(Error::msg(format!("option label {label:?} is repeated")));
        }
        out.push(t::EnvVarOption {
            label,
            value: o.value.clone(),
        });
    }
    Ok(out)
}

/// The value, options and selected columns to store. With options, the
/// selected label falls back to the first option and the value mirrors the
/// selected option; without, the plain value is kept.
pub fn env_store(
    value: &str,
    opts: &[t::EnvVarOption],
    selected: &str,
) -> Result<(String, String, String)> {
    if opts.is_empty() {
        return Ok((value.to_string(), "[]".to_string(), String::new()));
    }
    let idx = opts.iter().position(|o| o.label == selected).unwrap_or(0);
    let data = gojson::to_string(opts)?;
    Ok((opts[idx].value.clone(), data, opts[idx].label.clone()))
}

/// `env_store` after editing the value of `v`: on a variable with options the
/// edit lands on the selected option.
pub fn env_store_value(v: &t::EnvVar, value: &str) -> Result<(String, String, String)> {
    let mut opts = v.options.clone();
    for (i, o) in opts.iter_mut().enumerate() {
        if o.label == v.selected || (v.selected.is_empty() && i == 0) {
            o.value = value.to_string();
            break;
        }
    }
    env_store(value, &opts, &v.selected)
}

impl Q<'_> {
    pub fn list_env_vars_t(&self, config_set_id: i64) -> Result<Vec<t::EnvVar>> {
        Ok(self
            .list_env_vars_by_config_set(config_set_id)?
            .iter()
            .map(env_var_from)
            .collect())
    }

    pub fn env_to_record(&self, config_set_id: i64) -> Result<HashMap<String, String>> {
        Ok(self
            .list_env_vars_by_config_set(config_set_id)?
            .into_iter()
            .map(|r| (r.key, r.value))
            .collect())
    }

    pub fn upsert_env_var_by_key(
        &self,
        config_set_id: i64,
        key: &str,
        value: &str,
        private: bool,
    ) -> Result<t::EnvVar> {
        if let Some(existing) = self.get_env_var_by_key(config_set_id, key)? {
            if existing.shared_var_id.is_some() {
                return Ok(env_var_from(&existing)); // shared rows belong to the workspace
            }
            let (val, opts, sel) = env_store_value(&env_var_from(&existing), value)?;
            let row = self
                .update_env_var(&UpdateEnvVarParams {
                    key: existing.key.clone(),
                    value: val,
                    private: bool_int(private),
                    options: opts,
                    selected: sel,
                    id: existing.id,
                })?
                .ok_or_else(|| Error::Sqlite(rusqlite::Error::QueryReturnedNoRows))?;
            return Ok(env_var_from(&row));
        }
        let row = self.create_env_var(&CreateEnvVarParams {
            config_set_id,
            key: key.to_string(),
            value: value.to_string(),
            private: bool_int(private),
            options: "[]".to_string(),
            selected: String::new(),
        })?;
        Ok(env_var_from(&row))
    }

    // ---- env providers ---------------------------------------------------

    /// The env provider of an app config set (`shared` false) or a workspace
    /// shared set (`shared` true); the default (30 s timeout) when none is
    /// saved. Stored fields overlay the defaults, as `json.Unmarshal` does
    /// into a pre-filled struct (`null` leaves a field alone).
    pub fn env_provider(&self, shared: bool, id: i64) -> Result<t::EnvProvider> {
        let raw = if shared {
            self.get_shared_env_provider(id)?
        } else {
            self.get_app_env_provider(id)?
        };
        let mut p = t::EnvProvider {
            timeout: 30,
            ..Default::default()
        };
        let Some(raw) = raw else { return Ok(p) };
        let stored: BTreeMap<String, serde_json::Value> =
            serde_json::from_str(&raw).map_err(|e| Error::msg(e.to_string()))?;
        let mut merged = serde_json::to_value(&p).map_err(|e| Error::msg(e.to_string()))?;
        if let Some(obj) = merged.as_object_mut() {
            for (k, v) in stored {
                if !v.is_null() {
                    obj.insert(k, v);
                }
            }
        }
        p = serde_json::from_value(merged).map_err(|e| Error::msg(e.to_string()))?;
        Ok(p)
    }

    pub fn save_env_provider(&self, shared: bool, id: i64, p: &t::EnvProvider) -> Result<()> {
        let raw = gojson::to_string(p)?;
        if shared {
            self.save_shared_env_provider(id, &raw)
        } else {
            self.save_app_env_provider(id, &raw)
        }
    }
}
