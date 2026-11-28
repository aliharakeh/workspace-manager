//! Port of `repo_config_copy.go`: copying parts of one config set into another.

use crate::db::{Q, bool_int};
use crate::error::{Error, Result};
use crate::queries::{CreateEnvVarParams, CreateTemplateParams};
use crate::repo::env_vars::env_store;
use crate::repo::run_configs::RunSaveInput;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use wm_api::types as t;

/// Whether a selector is on. Go's `any`: nil is on (everything); a bool is
/// itself; a list is on when non-empty; anything else is off. (`None` is also
/// how a JSON `null` arrives.)
fn is_part_enabled(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => true,
        Some(Value::Bool(b)) => *b,
        Some(Value::Array(a)) => !a.is_empty(),
        Some(_) => false,
    }
}

/// Port of `HasAnyPart`: whether `parts` selects anything to copy (`None`
/// copies everything).
pub fn has_any_part(parts: Option<&t::CopyParts>) -> bool {
    let Some(p) = parts else { return true };
    (p.run_configs.is_some() && is_part_enabled(p.run_configs.as_ref()))
        || is_part_enabled(p.env.as_ref())
        || is_part_enabled(p.templates.as_ref())
        || is_part_enabled(p.dev.as_ref())
        || is_part_enabled(p.prod.as_ref())
        || is_part_enabled(p.build.as_ref())
        || is_part_enabled(p.setup.as_ref())
}

/// Go's `fmt.Sprint` of a decoded JSON value.
fn sprint(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "<nil>".to_string(),
        Value::Number(n) => match n.as_f64() {
            Some(f) if n.is_f64() && f.fract() == 0.0 && f.abs() < 1e21 => format!("{f:.0}"),
            _ => n.to_string(),
        },
        other => other.to_string(),
    }
}

/// `(all, items, skip)`: copy everything, or only `items`, or nothing.
fn string_list(v: Option<&Value>) -> (bool, Vec<String>, bool) {
    match v {
        None | Some(Value::Null) => (true, Vec::new(), false),
        Some(Value::Bool(false)) => (false, Vec::new(), true),
        Some(Value::Bool(true)) => (true, Vec::new(), false),
        Some(Value::Array(a)) => (false, a.iter().map(sprint).collect(), false),
        Some(_) => (true, Vec::new(), false),
    }
}

fn int_list(v: Option<&Value>) -> (bool, Vec<i64>, bool) {
    match v {
        None | Some(Value::Null) => (true, Vec::new(), false),
        Some(Value::Bool(false)) => (false, Vec::new(), true),
        Some(Value::Bool(true)) => (true, Vec::new(), false),
        Some(Value::Array(a)) => {
            let ids = a
                .iter()
                .filter_map(|x| match x {
                    Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
                    Value::String(s) => s.parse::<i64>().ok(),
                    _ => None,
                })
                .collect();
            (false, ids, false)
        }
        Some(_) => (true, Vec::new(), false),
    }
}

impl Q<'_> {
    /// Copies the selected parts of config set `source_id` into `target_id`
    /// (same app). `parts` `None` copies everything. Not atomic by itself, as
    /// in Go; wrap it in `Db::tx` or `Q::atomic` for that.
    pub fn copy_from(
        &self,
        source_id: i64,
        target_id: i64,
        parts: Option<&t::CopyParts>,
    ) -> Result<()> {
        let source = self.get_config_set_t(source_id)?;
        let target = self.get_config_set_t(target_id)?;
        if source.app_id != target.app_id {
            return Err(Error::msg("Config sets must belong to the same app"));
        }
        if source_id == target_id {
            return Ok(());
        }
        let (mut env_all, mut env_items, mut env_skip) = string_list(None);
        let (mut tpl_all, mut tpl_items, mut tpl_skip) = string_list(None);
        // What to copy of the command lists, by kind (absent: all).
        let mut cmd_parts: HashMap<String, Option<Value>> = HashMap::new();
        if let Some(p) = parts {
            (env_all, env_items, env_skip) = string_list(p.env.as_ref());
            (tpl_all, tpl_items, tpl_skip) = string_list(p.templates.as_ref());
            cmd_parts.insert(t::KIND_DEV.into(), p.dev.clone());
            cmd_parts.insert(t::KIND_PROD.into(), p.prod.clone());
            cmd_parts.insert(t::KIND_BUILD.into(), p.build.clone());
            cmd_parts.insert(t::KIND_SETUP.into(), p.setup.clone());
        }
        let configs = self.list_run_configs_t(source_id)?;
        let mut cmd_kinds: Vec<String> = Vec::new();
        let mut cfgs: HashMap<String, t::RunConfig> = HashMap::new();
        for cfg in configs {
            cmd_kinds.push(cfg.kind.clone());
            cfgs.insert(cfg.kind.clone(), cfg);
        }
        let legacy = |k: &str| {
            k == t::KIND_DEV || k == t::KIND_PROD || k == t::KIND_BUILD || k == t::KIND_SETUP
        };
        match parts {
            Some(p) if p.run_configs.is_some() => {
                let (all, keys, skip) = string_list(p.run_configs.as_ref());
                for key in &keys {
                    if !cfgs.contains_key(key) {
                        cmd_kinds.push(key.clone());
                    }
                }
                for kind in &cmd_kinds {
                    let on = !skip && (all || keys.contains(kind));
                    cmd_parts.insert(kind.clone(), Some(Value::Bool(on)));
                }
            }
            Some(_) => {
                for kind in &cmd_kinds {
                    if !legacy(kind) {
                        cmd_parts.insert(kind.clone(), Some(Value::Bool(false)));
                    }
                }
            }
            None => {}
        }
        let mut cmd_skip = true;
        for kind in &cmd_kinds {
            let (_, _, skip) = int_list(cmd_parts.get(kind).and_then(|v| v.as_ref()));
            if !skip {
                cmd_skip = false;
            }
        }
        if env_skip && tpl_skip && cmd_skip {
            return Err(Error::msg("Select at least one part to copy"));
        }

        if !env_skip {
            let source_env = self.list_env_vars_t(source_id)?;
            self.delete_own_env_vars_by_config_set(target_id)?;
            // Shared rows of the target stay, so a copied key that one already
            // uses is skipped.
            let mut shared: HashSet<String> = HashSet::new();
            if let Ok(kept) = self.list_env_vars_t(target_id) {
                for k in kept {
                    if k.shared_var_id.is_some() {
                        shared.insert(k.key);
                    }
                }
            }
            for v in &source_env {
                if env_all || env_items.contains(&v.key) {
                    if shared.contains(&v.key) {
                        continue;
                    }
                    let (val, opts, sel) = env_store(&v.value, &v.options, &v.selected)?;
                    self.create_env_var(&CreateEnvVarParams {
                        config_set_id: target_id,
                        key: v.key.clone(),
                        value: val,
                        private: bool_int(v.private),
                        options: opts,
                        selected: sel,
                    })?;
                }
            }
        }
        if !env_skip {
            let mut p = self.env_provider(false, source_id)?;
            if !env_all {
                p = t::EnvProvider {
                    timeout: 30,
                    ..Default::default()
                };
            }
            self.save_env_provider(false, target_id, &p)?;
        }
        if !tpl_skip {
            let source_tpl = self.list_templates_t(source_id)?;
            self.delete_templates_by_config_set(target_id)?;
            for tpl in &source_tpl {
                if tpl_all || tpl_items.contains(&tpl.file_path) {
                    self.create_template(&CreateTemplateParams {
                        config_set_id: target_id,
                        file_path: tpl.file_path.clone(),
                        content: tpl.content.clone(),
                        private: bool_int(tpl.private),
                    })?;
                }
            }
        }
        for kind in &cmd_kinds {
            let (all, ids, skip) = int_list(cmd_parts.get(kind).and_then(|v| v.as_ref()));
            if skip {
                continue;
            }
            let Some(source_cfg) = cfgs.get(kind) else {
                self.delete_run_config(target_id, kind)?;
                continue;
            };
            let cmds: Vec<t::RunCommandInput> = source_cfg
                .commands
                .iter()
                .filter(|c| all || ids.contains(&c.id))
                .map(|c| t::RunCommandInput {
                    label: c.label.clone(),
                    command: c.command.clone(),
                })
                .collect();
            self.save_named_run(
                target_id,
                kind,
                &RunSaveInput {
                    name: Some(source_cfg.name.clone()),
                    detect_ready: Some(source_cfg.detect_ready),
                    mode: Some(source_cfg.mode.clone()),
                    commands: Some(cmds),
                },
            )?;
        }
        Ok(())
    }
}
