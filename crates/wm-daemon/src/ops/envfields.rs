//! The rules every variable is written with (Go: `envFields`, `mergeEnvUpdate`,
//! `newEnvFields`, `hasOptionLabel`; they live in `shared.go` there). Used by
//! app variables (`config.rs`) and workspace shared variables (`shared.rs`).

use wm_api::types as t;
use wm_api::{Error, Result};
use wm_db::{decode_env_options, env_store, env_store_value, normalize_env_options};

/// The stored columns of a variable after its rules are applied.
#[derive(Debug, Clone)]
pub(crate) struct EnvFields {
    pub key: String,
    pub value: String,
    /// The `options` column (JSON).
    pub options: String,
    pub selected: String,
    pub private: bool,
}

pub(crate) fn has_option_label(opts: &[t::EnvVarOption], label: &str) -> bool {
    opts.iter().any(|o| o.label == label)
}

/// Applies an update to a variable the way every variable is edited: a value
/// edit on a choice lands on the selected option, new options replace the list,
/// and the selected label must be one of them.
pub(crate) fn merge_env_update(cur: &t::EnvVar, body: &t::EnvVarUpdateInput) -> Result<EnvFields> {
    let mut key = cur.key.clone();
    let mut value = cur.value.clone();
    let mut private = cur.private;
    let mut opts = cur.options.clone();
    let mut selected = cur.selected.clone();
    if let Some(k) = &body.key {
        key = k.trim().to_string();
        if key.is_empty() {
            return Err(Error::failed("key cannot be empty"));
        }
    }
    if let Some(v) = &body.value {
        value = v.clone();
    }
    if let Some(p) = body.private {
        private = p;
    }
    if body.value.is_some() && body.options.is_none() && !opts.is_empty() {
        // A value edit on a choice lands on the selected option.
        let (_, opts_json, _) = env_store_value(cur, &value)?;
        opts = decode_env_options(&opts_json);
    }
    if let Some(new_opts) = &body.options {
        opts = normalize_env_options(new_opts)?;
        if body.selected.is_none() && !has_option_label(&opts, &selected) {
            selected = String::new(); // the old choice is gone: fall back to the first option
        }
    }
    if let Some(s) = &body.selected {
        selected = s.clone();
        if !selected.is_empty() && !has_option_label(&opts, &selected) {
            return Err(Error::failed(format!(
                "selected {selected:?} is not one of the options"
            )));
        }
    }
    let (value, options, selected) = env_store(&value, &opts, &selected)?;
    Ok(EnvFields {
        key,
        value,
        options,
        selected,
        private,
    })
}

/// Validates a new variable the way `env_vars_create` does.
pub(crate) fn new_env_fields(body: &t::EnvVarCreateInput) -> Result<EnvFields> {
    let key = body.key.trim().to_string();
    if key.is_empty() {
        return Err(Error::failed("key is required"));
    }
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
    Ok(EnvFields {
        key,
        value,
        options,
        selected,
        private,
    })
}
