//! Applying a reviewed set of staged edits (port of `applychanges.go`).

use std::collections::HashMap;

use wm_api::types as t;
use wm_api::{Error, Result};
use wm_db::bool_int;
use wm_db::queries::{CreateEnvVarParams, UpdateEnvVarParams, UpdateTemplateParams};

use super::Ops;

impl Ops {
    /// Writes a reviewed set of staged edits to a config set in one call, so
    /// they cannot half-land while a review UI is still running: env upserts
    /// and deletes, template content, and the dev, prod and build command
    /// lists. Values excluded from AI are never touched.
    pub fn config_sets_apply_changes(
        &self,
        app_id: i64,
        config_set_id: i64,
        patch: t::AppAIPatch,
    ) -> Result<()> {
        // Every edit runs in one transaction: they all land, or none does.
        let set = self.db.with(|q| q.get_config_set_t(config_set_id))?;
        if set.app_id != app_id {
            return Err(Error::failed("Config set not found"));
        }
        let (env_changed, templates_changed, run_changed) = self.db.tx(|q| {
            let vars = q.list_env_vars_t(config_set_id)?;
            let mut by_key: HashMap<String, t::EnvVar> =
                vars.into_iter().map(|v| (v.key.clone(), v)).collect();

            let (mut env_changed, mut templates_changed, mut run_changed) = (false, false, false);
            if let Some(env) = &patch.env {
                for key in &env.delete {
                    let Some(v) = by_key.get(key) else { continue };
                    if v.private || v.shared_var_id.is_some() {
                        continue; // shared variables are edited in the workspace, never here
                    }
                    q.delete_env_var(v.id)?;
                    by_key.remove(key);
                    env_changed = true;
                }
                for up in &env.upsert {
                    if let Some(v) = by_key.get(&up.key) {
                        if v.private || v.shared_var_id.is_some() {
                            continue;
                        }
                        if v.value == up.value {
                            continue;
                        }
                        let (val, opts, sel) = wm_db::env_store_value(v, &up.value)?;
                        q.update_env_var(&UpdateEnvVarParams {
                            key: v.key.clone(),
                            value: val,
                            private: bool_int(v.private),
                            options: opts,
                            selected: sel,
                            id: v.id,
                        })?;
                        env_changed = true;
                        continue;
                    }
                    q.create_env_var(&CreateEnvVarParams {
                        config_set_id,
                        key: up.key.clone(),
                        value: up.value.clone(),
                        private: bool_int(false),
                        options: "[]".into(),
                        selected: String::new(),
                    })?;
                    env_changed = true;
                }
            }

            let tpls = q.list_templates_t(config_set_id)?;
            let by_path: HashMap<String, t::Template> =
                tpls.into_iter().map(|t| (t.file_path.clone(), t)).collect();
            for tp in &patch.templates {
                let Some(existing) = by_path.get(&tp.file_path.replace('\\', "/")) else {
                    continue;
                };
                if existing.private || existing.content == tp.content {
                    continue;
                }
                q.update_template(&UpdateTemplateParams {
                    file_path: existing.file_path.clone(),
                    content: tp.content.clone(),
                    private: bool_int(false),
                    id: existing.id,
                })?;
                templates_changed = true;
            }

            for (kind, list) in [
                (t::KIND_DEV, &patch.dev),
                (t::KIND_PROD, &patch.prod),
                (t::KIND_BUILD, &patch.build),
            ] {
                let Some(list) = list else { continue };
                save_command_list(q, config_set_id, kind, list)?;
                run_changed = true;
            }
            Ok((env_changed, templates_changed, run_changed))
        })?;

        if env_changed {
            self.changed("envVar", &[app_id]);
        }
        if templates_changed {
            self.changed("template", &[app_id]);
        }
        if run_changed {
            self.changed("runConfig", &[app_id]);
        }
        Ok(())
    }
}

/// Writes a staged command list, keeping the current commands when the
/// patch only changed the mode.
fn save_command_list(
    q: &wm_db::Q<'_>,
    config_set_id: i64,
    kind: &str,
    list: &t::AppAIRunPatch,
) -> wm_db::Result<()> {
    let cmds: Vec<t::RunCommandInput> = if let Some(commands) = &list.commands {
        commands
            .iter()
            .map(|c| t::RunCommandInput {
                label: c.label.clone(),
                command: c.command.clone(),
            })
            .collect()
    } else {
        let cfg = q.get_or_create_run_config(config_set_id, kind)?;
        cfg.commands
            .iter()
            .map(|c| t::RunCommandInput {
                label: c.label.clone(),
                command: c.command.clone(),
            })
            .collect()
    };
    q.upsert_run_config(config_set_id, kind, list.mode.as_deref(), Some(&cmds))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::testutil::setup;
    use wm_api::types as t;

    #[test]
    fn writes_are_announced() {
        let f = setup();
        f.rec.clear();
        let name = "renamed".to_string();
        f.o.apps_update(
            f.app_id,
            t::AppUpdateInput {
                name: Some(name),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(
            !f.rec.entities().is_empty(),
            "a write did not reach the publisher"
        );
    }

    #[test]
    fn failed_apply_changes_writes_nothing() {
        let f = setup();
        f.o.env_vars_create(
            f.app_id,
            0,
            t::EnvVarCreateInput {
                key: "PORT".into(),
                value: Some("1".into()),
                ..Default::default()
            },
        )
        .unwrap();
        let set = f.o.config_sets_list(f.app_id).unwrap()[0].id;
        f.rec.clear();
        let up = |k: &str, v: &str| t::AppAIEnvUpsert {
            key: k.into(),
            value: v.into(),
        };
        // The second NEW is a duplicate key: the whole patch must roll back.
        let patch = t::AppAIPatch {
            env: Some(t::AppAIEnvPatch {
                upsert: vec![up("PORT", "2"), up("NEW", "x"), up("NEW", "y")],
                delete: vec![],
            }),
            ..Default::default()
        };
        assert!(f.o.config_sets_apply_changes(f.app_id, set, patch).is_err());
        let vars = f.o.env_vars_list(f.app_id, 0).unwrap();
        let got: Vec<_> = vars.into_iter().map(|v| (v.key, v.value)).collect();
        assert_eq!(got, vec![("PORT".to_string(), "1".to_string())]);
        assert!(f.rec.entities().is_empty(), "{:?}", f.rec.entities());
    }

    #[test]
    fn apply_changes_writes_and_skips_excluded_values() {
        let f = setup();
        for (key, val, private) in [("PORT", "1", false), ("SECRET", "secret", true)] {
            f.o.env_vars_create(
                f.app_id,
                0,
                t::EnvVarCreateInput {
                    key: key.into(),
                    value: Some(val.into()),
                    private: Some(private),
                    ..Default::default()
                },
            )
            .unwrap();
        }
        let sets = f.o.config_sets_list(f.app_id).unwrap();
        assert!(!sets.is_empty());
        f.rec.clear();
        let patch = t::AppAIPatch {
            env: Some(t::AppAIEnvPatch {
                upsert: vec![
                    t::AppAIEnvUpsert {
                        key: "PORT".into(),
                        value: "2".into(),
                    },
                    t::AppAIEnvUpsert {
                        key: "SECRET".into(),
                        value: "leaked".into(),
                    },
                    t::AppAIEnvUpsert {
                        key: "NEW".into(),
                        value: "x".into(),
                    },
                ],
                delete: vec![],
            }),
            ..Default::default()
        };
        f.o.config_sets_apply_changes(f.app_id, sets[0].id, patch)
            .unwrap();
        let vars = f.o.env_vars_list(f.app_id, 0).unwrap();
        let got: std::collections::HashMap<_, _> =
            vars.into_iter().map(|v| (v.key, v.value)).collect();
        assert_eq!(got["PORT"], "2");
        assert_eq!(got["NEW"], "x");
        assert_eq!(got["SECRET"], "secret");
        let ents = f.rec.entities();
        assert_eq!(ents.first().map(String::as_str), Some("envVar"), "{ents:?}");
    }
}
