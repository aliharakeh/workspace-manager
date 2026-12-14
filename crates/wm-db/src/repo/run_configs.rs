//! Port of `repo_run_configs.go`.

use crate::db::{Q, bool_int};
use crate::error::{Error, Result};
use crate::models::{RunCommand, RunConfig};
use crate::queries::CreateRunCommandParams;
use wm_api::types as t;

/// What `save_named_run` takes. Go used `types.RunConfigSaveInput`, where
/// `Commands == nil` (leave the commands alone) differs from an empty slice
/// (delete them all); `commands` keeps that distinction, as does
/// `wm_api::types::RunConfigSaveInput.commands`.
#[derive(Debug, Clone, Default)]
pub struct RunSaveInput {
    pub name: Option<String>,
    pub detect_ready: Option<bool>,
    pub mode: Option<String>,
    pub commands: Option<Vec<t::RunCommandInput>>,
}

impl From<t::RunConfigSaveInput> for RunSaveInput {
    fn from(b: t::RunConfigSaveInput) -> Self {
        RunSaveInput {
            name: b.name,
            detect_ready: b.detect_ready,
            mode: b.mode,
            commands: b.commands,
        }
    }
}

pub fn default_run_name(kind: &str) -> String {
    match kind {
        t::KIND_DEV => "Dev",
        t::KIND_PROD => "Prod",
        t::KIND_BUILD => "Build",
        t::KIND_SETUP => "Setup",
        other => other,
    }
    .to_string()
}

/// The execution mode a new config of the kind starts with: a dev and prod
/// start processes together; build and setup run steps in order.
pub fn default_mode(kind: &str) -> &'static str {
    if kind == t::KIND_BUILD || kind == t::KIND_SETUP {
        "sequential"
    } else {
        "parallel"
    }
}

pub fn run_command_from(row: &RunCommand) -> t::RunCommand {
    t::RunCommand {
        id: row.id,
        run_config_id: row.run_config_id,
        label: row.label.clone(),
        command: row.command.clone(),
        sort_order: row.sort_order,
        created_at: row.created_at.clone(),
        updated_at: row.updated_at.clone(),
    }
}

/// The listing rules of list_run_configs_t over stored configurations.
pub(crate) fn named_run_configs(raw: Vec<t::RunConfig>) -> Vec<t::RunConfig> {
    raw.into_iter()
        .filter(|c| !(c.name.is_empty() && c.commands.is_empty()))
        .map(|mut c| {
            if c.name.is_empty() {
                c.name = default_run_name(&c.kind);
            }
            c
        })
        .collect()
}
impl Q<'_> {
    /// Lists the set's named configurations. A row with no name and no
    /// commands is an empty legacy placeholder and is left out; one with
    /// commands but no name shows its default name.
    pub fn list_run_configs_t(&self, set_id: i64) -> Result<Vec<t::RunConfig>> {
        Ok(named_run_configs(self.list_run_configs_raw(set_id)?))
    }

    /// Every configuration row of the set with its commands, as stored.
    pub(crate) fn list_run_configs_raw(&self, set_id: i64) -> Result<Vec<t::RunConfig>> {
        self.list_run_configs(set_id)?
            .iter()
            .map(|row| self.with_commands(row))
            .collect()
    }

    /// Commits metadata and commands together, including on legacy calls.
    pub fn save_named_run(
        &self,
        set_id: i64,
        kind: &str,
        body: &RunSaveInput,
    ) -> Result<t::RunConfig> {
        self.atomic(|q| {
            let cfg = q.upsert_run_config(
                set_id,
                kind,
                body.mode.as_deref(),
                body.commands.as_deref(),
            )?;
            let mut name = cfg.name.clone();
            let mut ready = cfg.detect_ready;
            if name.is_empty() {
                name = default_run_name(kind);
            }
            if let Some(n) = &body.name {
                name = n.trim().to_string();
            }
            if let Some(r) = body.detect_ready {
                ready = r;
            }
            let duplicate: i64 = q.conn().query_row(
                "SELECT count(*) FROM run_configs WHERE config_set_id = ? AND id <> ? AND lower(name) = lower(?)",
                rusqlite::params![set_id, cfg.id, name],
                |r| r.get(0),
            )?;
            if duplicate > 0 {
                return Err(Error::msg(
                    "A run configuration with this name already exists",
                ));
            }
            let row = q
                .update_run_config_details(&name, bool_int(ready), cfg.id)?
                .ok_or(Error::Sqlite(rusqlite::Error::QueryReturnedNoRows))?;
            q.with_commands(&row)
        })
    }

    fn with_commands(&self, cfg: &RunConfig) -> Result<t::RunConfig> {
        let cmds = self.list_run_commands(cfg.id)?;
        Ok(t::RunConfig {
            id: cfg.id,
            config_set_id: cfg.config_set_id,
            kind: cfg.kind.clone(),
            mode: cfg.mode.clone(),
            name: cfg.name.clone(),
            detect_ready: cfg.detect_ready != 0,
            created_at: cfg.created_at.clone(),
            updated_at: cfg.updated_at.clone(),
            commands: cmds.iter().map(run_command_from).collect(),
        })
    }

    pub fn get_or_create_run_config(&self, config_set_id: i64, kind: &str) -> Result<t::RunConfig> {
        if let Some(cfg) = self.get_run_config_by_config_set(config_set_id, kind)? {
            return self.with_commands(&cfg);
        }
        let created = self.create_run_config(config_set_id, kind, default_mode(kind))?;
        let created = self
            .update_run_config_details(
                &default_run_name(kind),
                bool_int(t::is_serving(kind)),
                created.id,
            )?
            .ok_or(Error::Sqlite(rusqlite::Error::QueryReturnedNoRows))?;
        self.with_commands(&created)
    }

    /// `None` when the set has no configuration of that kind.
    pub fn get_run_config_by_config_set_t(
        &self,
        config_set_id: i64,
        kind: &str,
    ) -> Result<Option<t::RunConfig>> {
        match self.get_run_config_by_config_set(config_set_id, kind)? {
            Some(cfg) => Ok(Some(self.with_commands(&cfg)?)),
            None => Ok(None),
        }
    }

    /// Creates or updates the configuration of `kind`. `commands` `None`
    /// leaves the commands alone; `Some` replaces them (in order).
    pub fn upsert_run_config(
        &self,
        config_set_id: i64,
        kind: &str,
        mode: Option<&str>,
        commands: Option<&[t::RunCommandInput]>,
    ) -> Result<t::RunConfig> {
        let mode = mode.filter(|m| !m.is_empty());
        let mut cfg = match self.get_run_config_by_config_set(config_set_id, kind)? {
            None => {
                let m = mode.unwrap_or(default_mode(kind));
                let created = self.create_run_config(config_set_id, kind, m)?;
                self.update_run_config_details(
                    &default_run_name(kind),
                    bool_int(t::is_serving(kind)),
                    created.id,
                )?
                .ok_or(Error::Sqlite(rusqlite::Error::QueryReturnedNoRows))?
            }
            Some(existing) => match mode {
                Some(m) => self
                    .update_run_config_mode(m, existing.id)?
                    .ok_or(Error::Sqlite(rusqlite::Error::QueryReturnedNoRows))?,
                None => existing,
            },
        };
        if let Some(commands) = commands {
            self.delete_run_commands(cfg.id)?;
            for (i, cmd) in commands.iter().enumerate() {
                self.create_run_command(&CreateRunCommandParams {
                    run_config_id: cfg.id,
                    label: cmd.label.clone(),
                    command: cmd.command.clone(),
                    sort_order: i as i64,
                })?;
            }
            cfg = self
                .touch_run_config(cfg.id)?
                .ok_or(Error::Sqlite(rusqlite::Error::QueryReturnedNoRows))?;
        }
        self.with_commands(&cfg)
    }
}
