//! Named run configurations (the `RunConfig*` part of `runner.go`).

use wm_api::types as t;
use wm_api::{Error, Result};
use wm_db::{default_mode, default_run_name};

use super::{Ops, ok};

/// Rejects unknown command lists.
pub(crate) fn check_config_kind(kind: &str) -> Result<()> {
    if kind.trim().is_empty() || kind.len() > 128 {
        return Err(Error::failed(
            "configuration key must be between 1 and 128 characters",
        ));
    }
    Ok(())
}

impl Ops {
    /// The config set's (the active one when `set_id` is 0) commands of a kind.
    pub fn run_config_get(&self, app_id: i64, set_id: i64, kind: &str) -> Result<t::RunConfig> {
        check_config_kind(kind)?;
        self.db.with(|q| q.get_app_t(app_id))?;
        let set = self.target_set(app_id, set_id)?;
        if let Some(cfg) = self
            .db
            .with(|q| q.get_run_config_by_config_set_t(set.id, kind))?
        {
            return Ok(cfg);
        }
        Ok(t::RunConfig {
            config_set_id: set.id,
            kind: kind.to_string(),
            name: default_run_name(kind),
            detect_ready: t::is_serving(kind),
            mode: default_mode(kind).to_string(),
            commands: Vec::new(),
            ..Default::default()
        })
    }

    pub fn run_config_save(
        &self,
        app_id: i64,
        set_id: i64,
        kind: &str,
        mut body: t::RunConfigSaveInput,
    ) -> Result<t::RunConfig> {
        check_config_kind(kind)?;
        self.db.with(|q| q.get_app_t(app_id))?;
        if let Some(m) = &body.mode
            && m != "sequential"
            && m != "parallel"
        {
            return Err(Error::failed("mode must be sequential or parallel"));
        }
        if let Some(n) = &body.name {
            let n = n.trim();
            if n.is_empty() || n.len() > 128 {
                return Err(Error::invalid("Name must be between 1 and 128 characters"));
            }
        }
        if let Some(commands) = body.commands.take() {
            let mut cmds = Vec::with_capacity(commands.len());
            for c in commands {
                if c.command.trim().is_empty() {
                    return Err(Error::failed(
                        "Each command must have a non-empty command string",
                    ));
                }
                cmds.push(t::RunCommandInput {
                    label: c.label,
                    command: c.command.trim().to_string(),
                });
            }
            body.commands = Some(cmds);
        }
        let set = self.target_set(app_id, set_id)?;
        let st = self.runner_status(app_id);
        if st.running && st.config_set_id == set.id && st.kind == kind {
            return Err(Error::conflict("Stop this configuration before editing it"));
        }
        let cfg = self
            .db
            .with(|q| q.save_named_run(set.id, kind, &body.into()))?;
        self.changed("runConfig", &[app_id]);
        Ok(cfg)
    }

    pub fn run_config_list(&self, app_id: i64, set_id: i64) -> Result<Vec<t::RunConfig>> {
        let set = self.target_set(app_id, set_id)?;
        Ok(self.db.with(|q| q.list_run_configs_t(set.id))?)
    }

    pub fn run_config_delete(&self, app_id: i64, set_id: i64, kind: &str) -> Result<t::OkResult> {
        check_config_kind(kind)?;
        let set = self.target_set(app_id, set_id)?;
        let st = self.runner_status(app_id);
        if st.running && st.config_set_id == set.id && st.kind == kind {
            return Err(Error::conflict(
                "Stop this configuration before deleting it",
            ));
        }
        self.db.with(|q| q.delete_run_config(set.id, kind))?;
        self.changed("runConfig", &[app_id]);
        Ok(ok())
    }
}

#[cfg(test)]
mod tests {
    use super::super::testutil::setup;
    use wm_api::types as t;

    #[test]
    fn named_configuration_operations() {
        let f = setup();
        let o = &f.o;
        let configs = o.run_config_list(f.app_id, 0).unwrap();
        assert!(configs.is_empty(), "new app: {configs:?}");
        // Reading a legacy configuration must not populate a new app.
        o.run_config_get(f.app_id, 0, "dev").unwrap();
        assert!(
            o.run_config_list(f.app_id, 0).unwrap().is_empty(),
            "read created a configuration"
        );
        let name = "My checks".to_string();
        let mode = "sequential".to_string();
        let cfg = o
            .run_config_save(
                f.app_id,
                0,
                "custom-checks",
                t::RunConfigSaveInput {
                    name: Some(name.clone()),
                    mode: Some(mode.clone()),
                    detect_ready: Some(false),
                    commands: Some(vec![t::RunCommandInput {
                        label: None,
                        command: "echo checks".into(),
                    }]),
                },
            )
            .unwrap();
        assert!(
            cfg.name == name && cfg.mode == mode && !cfg.detect_ready,
            "{cfg:?}"
        );
        assert_eq!(
            f.rec.entities().last().map(String::as_str),
            Some("runConfig"),
            "save not announced"
        );
        assert!(
            o.run_config_save(
                f.app_id,
                0,
                "invalid",
                t::RunConfigSaveInput {
                    name: Some(" ".into()),
                    ..Default::default()
                }
            )
            .is_err(),
            "blank name accepted"
        );
        let app = o.apps_get(f.app_id).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let other = o
            .apps_create(
                app.workspace_id,
                t::AppCreateInput {
                    name: "other".into(),
                    project_path: dir.path().to_string_lossy().into_owned(),
                },
            )
            .unwrap();
        assert!(
            o.run_config_list(other.id, cfg.config_set_id).is_err(),
            "listed another app's configuration set"
        );
        assert!(
            o.runner_start(other.id, &cfg.kind, cfg.config_set_id)
                .is_err(),
            "started another app's configuration set"
        );
        o.run_config_delete(f.app_id, 0, &cfg.kind).unwrap();
        assert!(o.run_config_list(f.app_id, 0).unwrap().is_empty());
        assert_eq!(
            f.rec.entities().last().map(String::as_str),
            Some("runConfig"),
            "delete not announced"
        );
    }
}
