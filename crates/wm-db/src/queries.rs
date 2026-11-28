//! The sqlc queries of `queries.sql` as typed methods on [`Q`] (port of
//! `queries.sql.go`).
//!
//! Conventions, matching Go:
//!
//! * `get_*` and other `:one` queries that can match nothing return
//!   `Ok(None)` where Go returned `sql.ErrNoRows`.
//! * `:execrows` queries return the number of rows changed.
//! * `INSERT ... RETURNING` queries return the row.
//! * Parameter structs keep Go's names and fields (`CreateEnvVarParams`...).

use crate::db::Q;
use crate::error::Result;
use crate::models::*;
use rusqlite::{OptionalExtension, Params, Row, params};

#[derive(Debug, Clone, Default)]
pub struct BeginRunnerDiagnosticsParams {
    pub app_id: i64,
    pub session_id: String,
    pub snapshot: String,
}

#[derive(Debug, Clone, Default)]
pub struct CreateBlueprintParams {
    pub name: String,
    pub description: String,
    pub sample_name: String,
    pub create_folder: i64,
    pub commands: String,
}

#[derive(Debug, Clone, Default)]
pub struct CreateEnvVarParams {
    pub config_set_id: i64,
    pub key: String,
    pub value: String,
    pub private: i64,
    pub options: String,
    pub selected: String,
}

#[derive(Debug, Clone, Default)]
pub struct CreateNoteParams {
    pub app_id: i64,
    pub title: String,
    pub content: String,
    pub items: String,
    pub image: String,
}

#[derive(Debug, Clone, Default)]
pub struct CreateReadyUrlPatternParams {
    pub key: Option<String>,
    pub label: String,
    pub pattern: String,
    pub flags: String,
    pub sort_order: i64,
}

#[derive(Debug, Clone, Default)]
pub struct CreateRunCommandParams {
    pub run_config_id: i64,
    pub label: Option<String>,
    pub command: String,
    pub sort_order: i64,
}

#[derive(Debug, Clone, Default)]
pub struct CreateSharedEnvVarParams {
    pub config_set_id: i64,
    pub key: String,
    pub value: String,
    pub private: i64,
    pub options: String,
    pub selected: String,
    pub shared_var_id: Option<i64>,
}

#[derive(Debug, Clone, Default)]
pub struct CreateTemplateParams {
    pub config_set_id: i64,
    pub file_path: String,
    pub content: String,
    pub private: i64,
}

#[derive(Debug, Clone, Default)]
pub struct CreateWorkspaceEnvVarParams {
    pub workspace_config_set_id: i64,
    pub key: String,
    pub value: String,
    pub private: i64,
    pub options: String,
    pub selected: String,
}

#[derive(Debug, Clone, Default)]
pub struct PropagateSharedEnvVarParams {
    pub key: String,
    pub value: String,
    pub private: i64,
    pub options: String,
    pub selected: String,
    pub shared_var_id: i64,
}

#[derive(Debug, Clone, Default)]
pub struct UpdateBlueprintParams {
    pub name: String,
    pub description: String,
    pub sample_name: String,
    pub create_folder: i64,
    pub commands: String,
    pub id: i64,
}

#[derive(Debug, Clone, Default)]
pub struct UpdateEnvVarParams {
    pub key: String,
    pub value: String,
    pub private: i64,
    pub options: String,
    pub selected: String,
    pub id: i64,
}

#[derive(Debug, Clone, Default)]
pub struct UpdateNoteParams {
    pub title: String,
    pub content: String,
    pub items: String,
    pub image: String,
    pub id: i64,
    pub app_id: i64,
}

#[derive(Debug, Clone, Default)]
pub struct UpdateReadyUrlPatternSeedParams {
    pub key: Option<String>,
    pub label: String,
    pub flags: String,
    pub sort_order: i64,
    pub id: i64,
}

#[derive(Debug, Clone, Default)]
pub struct UpdateTemplateParams {
    pub file_path: String,
    pub content: String,
    pub private: i64,
    pub id: i64,
}

#[derive(Debug, Clone, Default)]
pub struct UpdateWorkspaceParams {
    pub name: String,
    pub icon: Option<String>,
    pub color: Option<String>,
    pub id: i64,
}

#[derive(Debug, Clone, Default)]
pub struct UpdateWorkspaceEnvVarParams {
    pub key: String,
    pub value: String,
    pub private: i64,
    pub options: String,
    pub selected: String,
    pub id: i64,
}

// ---- generic helpers -------------------------------------------------------

impl Q<'_> {
    fn one<T>(
        &self,
        sql: &str,
        p: impl Params,
        f: impl FnOnce(&Row<'_>) -> rusqlite::Result<T>,
    ) -> Result<T> {
        let mut st = self.conn().prepare_cached(sql)?;
        Ok(st.query_row(p, f)?)
    }

    fn opt<T>(
        &self,
        sql: &str,
        p: impl Params,
        f: impl FnOnce(&Row<'_>) -> rusqlite::Result<T>,
    ) -> Result<Option<T>> {
        let mut st = self.conn().prepare_cached(sql)?;
        Ok(st.query_row(p, f).optional()?)
    }

    fn many<T>(
        &self,
        sql: &str,
        p: impl Params,
        f: impl FnMut(&Row<'_>) -> rusqlite::Result<T>,
    ) -> Result<Vec<T>> {
        let mut st = self.conn().prepare_cached(sql)?;
        let rows = st.query_map(p, f)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    fn exec(&self, sql: &str, p: impl Params) -> Result<usize> {
        let mut st = self.conn().prepare_cached(sql)?;
        Ok(st.execute(p)?)
    }
}

const APP_ROW_SELECT: &str = "SELECT
  a.id, a.workspace_id, a.name, a.project_path, a.active_config_set_id,
  a.created_at, a.updated_at, a.exclude_from_start_all,
  cs.name AS active_config_set_name
FROM apps a
LEFT JOIN config_sets cs ON cs.id = a.active_config_set_id";

impl Q<'_> {
    // ---- workspaces --------------------------------------------------------

    pub fn list_workspaces(&self) -> Result<Vec<Workspace>> {
        self.many(
            "SELECT * FROM workspaces ORDER BY sort_order ASC, id ASC",
            [],
            Workspace::from_row,
        )
    }

    pub fn get_workspace(&self, id: i64) -> Result<Option<Workspace>> {
        self.opt(
            "SELECT * FROM workspaces WHERE id = ?",
            [id],
            Workspace::from_row,
        )
    }

    pub fn create_workspace(
        &self,
        name: &str,
        icon: Option<&str>,
        color: Option<&str>,
    ) -> Result<Workspace> {
        self.one(
            "INSERT INTO workspaces (name, icon, color, sort_order)
             VALUES (?1, ?2, ?3, (SELECT COALESCE(max(sort_order), -1) + 1 FROM workspaces))
             RETURNING *",
            params![name, icon, color],
            Workspace::from_row,
        )
    }

    pub fn set_workspace_sort_order(&self, sort_order: i64, id: i64) -> Result<()> {
        self.exec(
            "UPDATE workspaces SET sort_order = ? WHERE id = ?",
            [sort_order, id],
        )?;
        Ok(())
    }

    /// Returns the rows changed (0: no such workspace).
    pub fn set_workspace_pinned(&self, pinned: i64, id: i64) -> Result<usize> {
        self.exec(
            "UPDATE workspaces SET pinned = ? WHERE id = ?",
            [pinned, id],
        )
    }

    pub fn update_workspace(&self, a: &UpdateWorkspaceParams) -> Result<Option<Workspace>> {
        self.opt(
            "UPDATE workspaces SET name = ?, icon = ?, color = ?, updated_at = datetime('now')
             WHERE id = ? RETURNING *",
            params![a.name, a.icon, a.color, a.id],
            Workspace::from_row,
        )
    }

    pub fn delete_workspace(&self, id: i64) -> Result<usize> {
        self.exec("DELETE FROM workspaces WHERE id = ?", [id])
    }

    // ---- apps --------------------------------------------------------------

    pub fn list_apps_by_workspace(&self, workspace_id: i64) -> Result<Vec<AppRow>> {
        self.many(
            &format!(
                "{APP_ROW_SELECT} WHERE a.workspace_id = ? ORDER BY a.sort_order ASC, a.id ASC"
            ),
            [workspace_id],
            AppRow::from_row,
        )
    }

    pub fn get_app(&self, id: i64) -> Result<Option<AppRow>> {
        self.opt(
            &format!("{APP_ROW_SELECT} WHERE a.id = ?"),
            [id],
            AppRow::from_row,
        )
    }

    pub fn create_app(&self, workspace_id: i64, name: &str, project_path: &str) -> Result<App> {
        self.one(
            "INSERT INTO apps (workspace_id, name, project_path, sort_order)
             VALUES (?1, ?2, ?3,
               (SELECT COALESCE(max(sort_order), -1) + 1 FROM apps WHERE workspace_id = ?1))
             RETURNING *",
            params![workspace_id, name, project_path],
            App::from_row,
        )
    }

    pub fn set_app_sort_order(&self, sort_order: i64, id: i64, workspace_id: i64) -> Result<()> {
        self.exec(
            "UPDATE apps SET sort_order = ? WHERE id = ? AND workspace_id = ?",
            [sort_order, id, workspace_id],
        )?;
        Ok(())
    }

    pub fn update_app(&self, name: &str, project_path: &str, id: i64) -> Result<Option<App>> {
        self.opt(
            "UPDATE apps SET name = ?, project_path = ?, updated_at = datetime('now')
             WHERE id = ? RETURNING *",
            params![name, project_path, id],
            App::from_row,
        )
    }

    pub fn set_active_config_set(
        &self,
        active_config_set_id: Option<i64>,
        id: i64,
    ) -> Result<Option<App>> {
        self.opt(
            "UPDATE apps SET active_config_set_id = ?, updated_at = datetime('now')
             WHERE id = ? RETURNING *",
            params![active_config_set_id, id],
            App::from_row,
        )
    }

    pub fn set_app_exclude_from_start_all(&self, exclude: i64, id: i64) -> Result<()> {
        self.exec(
            "UPDATE apps SET exclude_from_start_all = ?, updated_at = datetime('now') WHERE id = ?",
            [exclude, id],
        )?;
        Ok(())
    }

    pub fn delete_app(&self, id: i64) -> Result<usize> {
        self.exec("DELETE FROM apps WHERE id = ?", [id])
    }

    // ---- config sets -------------------------------------------------------

    pub fn list_config_sets_by_app(&self, app_id: i64) -> Result<Vec<ConfigSet>> {
        self.many(
            "SELECT * FROM config_sets WHERE app_id = ? ORDER BY name COLLATE NOCASE ASC",
            [app_id],
            ConfigSet::from_row,
        )
    }

    pub fn get_config_set(&self, id: i64) -> Result<Option<ConfigSet>> {
        self.opt(
            "SELECT * FROM config_sets WHERE id = ?",
            [id],
            ConfigSet::from_row,
        )
    }

    pub fn create_config_set(&self, app_id: i64, name: &str) -> Result<ConfigSet> {
        self.one(
            "INSERT INTO config_sets (app_id, name) VALUES (?, ?) RETURNING *",
            params![app_id, name],
            ConfigSet::from_row,
        )
    }

    pub fn update_config_set(&self, name: &str, id: i64) -> Result<Option<ConfigSet>> {
        self.opt(
            "UPDATE config_sets SET name = ?, updated_at = datetime('now') WHERE id = ? RETURNING *",
            params![name, id],
            ConfigSet::from_row,
        )
    }

    pub fn delete_config_set(&self, id: i64) -> Result<usize> {
        self.exec("DELETE FROM config_sets WHERE id = ?", [id])
    }

    pub fn set_config_set_shared_set(&self, shared_set_id: Option<i64>, id: i64) -> Result<()> {
        self.exec(
            "UPDATE config_sets SET shared_set_id = ?, updated_at = datetime('now') WHERE id = ?",
            params![shared_set_id, id],
        )?;
        Ok(())
    }

    // ---- env vars ----------------------------------------------------------

    pub fn list_env_vars_by_config_set(&self, config_set_id: i64) -> Result<Vec<EnvVar>> {
        self.many(
            "SELECT * FROM env_vars WHERE config_set_id = ? ORDER BY key COLLATE NOCASE ASC",
            [config_set_id],
            EnvVar::from_row,
        )
    }

    pub fn get_env_var(&self, id: i64) -> Result<Option<EnvVar>> {
        self.opt(
            "SELECT * FROM env_vars WHERE id = ?",
            [id],
            EnvVar::from_row,
        )
    }

    pub fn get_env_var_by_key(&self, config_set_id: i64, key: &str) -> Result<Option<EnvVar>> {
        self.opt(
            "SELECT * FROM env_vars WHERE config_set_id = ? AND key = ?",
            params![config_set_id, key],
            EnvVar::from_row,
        )
    }

    pub fn create_env_var(&self, a: &CreateEnvVarParams) -> Result<EnvVar> {
        self.one(
            "INSERT INTO env_vars (config_set_id, key, value, private, options, selected)
             VALUES (?, ?, ?, ?, ?, ?) RETURNING *",
            params![
                a.config_set_id,
                a.key,
                a.value,
                a.private,
                a.options,
                a.selected
            ],
            EnvVar::from_row,
        )
    }

    pub fn update_env_var(&self, a: &UpdateEnvVarParams) -> Result<Option<EnvVar>> {
        self.opt(
            "UPDATE env_vars
             SET key = ?, value = ?, private = ?, options = ?, selected = ?, updated_at = datetime('now')
             WHERE id = ? RETURNING *",
            params![a.key, a.value, a.private, a.options, a.selected, a.id],
            EnvVar::from_row,
        )
    }

    pub fn delete_env_var(&self, id: i64) -> Result<usize> {
        self.exec("DELETE FROM env_vars WHERE id = ?", [id])
    }

    pub fn delete_own_env_vars_by_config_set(&self, config_set_id: i64) -> Result<()> {
        self.exec(
            "DELETE FROM env_vars WHERE config_set_id = ? AND shared_var_id IS NULL",
            [config_set_id],
        )?;
        Ok(())
    }

    pub fn create_shared_env_var(&self, a: &CreateSharedEnvVarParams) -> Result<EnvVar> {
        self.one(
            "INSERT INTO env_vars (config_set_id, key, value, private, options, selected, shared_var_id)
             VALUES (?, ?, ?, ?, ?, ?, ?) RETURNING *",
            params![
                a.config_set_id,
                a.key,
                a.value,
                a.private,
                a.options,
                a.selected,
                a.shared_var_id
            ],
            EnvVar::from_row,
        )
    }

    pub fn propagate_shared_env_var(&self, a: &PropagateSharedEnvVarParams) -> Result<()> {
        self.exec(
            "UPDATE env_vars
             SET key = ?, value = ?, private = ?, options = ?, selected = ?, updated_at = datetime('now')
             WHERE shared_var_id = ?",
            params![a.key, a.value, a.private, a.options, a.selected, a.shared_var_id],
        )?;
        Ok(())
    }

    pub fn delete_shared_env_vars_by_config_set(&self, config_set_id: i64) -> Result<()> {
        self.exec(
            "DELETE FROM env_vars WHERE config_set_id = ? AND shared_var_id IS NOT NULL",
            [config_set_id],
        )?;
        Ok(())
    }

    pub fn detach_shared_env_vars_by_config_set(&self, config_set_id: i64) -> Result<()> {
        self.exec(
            "UPDATE env_vars SET shared_var_id = NULL WHERE config_set_id = ? AND shared_var_id IS NOT NULL",
            [config_set_id],
        )?;
        Ok(())
    }

    // ---- templates ---------------------------------------------------------

    pub fn list_templates_by_config_set(&self, config_set_id: i64) -> Result<Vec<Template>> {
        self.many(
            "SELECT * FROM templates WHERE config_set_id = ? ORDER BY file_path COLLATE NOCASE ASC",
            [config_set_id],
            Template::from_row,
        )
    }

    pub fn get_template(&self, id: i64) -> Result<Option<Template>> {
        self.opt(
            "SELECT * FROM templates WHERE id = ?",
            [id],
            Template::from_row,
        )
    }

    pub fn get_template_by_path(
        &self,
        config_set_id: i64,
        file_path: &str,
    ) -> Result<Option<Template>> {
        self.opt(
            "SELECT * FROM templates WHERE config_set_id = ? AND file_path = ?",
            params![config_set_id, file_path],
            Template::from_row,
        )
    }

    pub fn create_template(&self, a: &CreateTemplateParams) -> Result<Template> {
        self.one(
            "INSERT INTO templates (config_set_id, file_path, content, private)
             VALUES (?, ?, ?, ?) RETURNING *",
            params![a.config_set_id, a.file_path, a.content, a.private],
            Template::from_row,
        )
    }

    pub fn update_template(&self, a: &UpdateTemplateParams) -> Result<Option<Template>> {
        self.opt(
            "UPDATE templates
             SET file_path = ?, content = ?, private = ?, updated_at = datetime('now')
             WHERE id = ? RETURNING *",
            params![a.file_path, a.content, a.private, a.id],
            Template::from_row,
        )
    }

    pub fn delete_template(&self, id: i64) -> Result<usize> {
        self.exec("DELETE FROM templates WHERE id = ?", [id])
    }

    pub fn delete_templates_by_config_set(&self, config_set_id: i64) -> Result<()> {
        self.exec(
            "DELETE FROM templates WHERE config_set_id = ?",
            [config_set_id],
        )?;
        Ok(())
    }

    // ---- run configs -------------------------------------------------------

    pub fn get_run_config_by_config_set(
        &self,
        config_set_id: i64,
        kind: &str,
    ) -> Result<Option<RunConfig>> {
        self.opt(
            "SELECT * FROM run_configs WHERE config_set_id = ? AND kind = ?",
            params![config_set_id, kind],
            RunConfig::from_row,
        )
    }

    pub fn create_run_config(
        &self,
        config_set_id: i64,
        kind: &str,
        mode: &str,
    ) -> Result<RunConfig> {
        self.one(
            "INSERT INTO run_configs (config_set_id, kind, mode) VALUES (?, ?, ?) RETURNING *",
            params![config_set_id, kind, mode],
            RunConfig::from_row,
        )
    }

    pub fn list_run_configs(&self, config_set_id: i64) -> Result<Vec<RunConfig>> {
        self.many(
            "SELECT * FROM run_configs WHERE config_set_id = ? ORDER BY id",
            [config_set_id],
            RunConfig::from_row,
        )
    }

    pub fn update_run_config_details(
        &self,
        name: &str,
        detect_ready: i64,
        id: i64,
    ) -> Result<Option<RunConfig>> {
        self.opt(
            "UPDATE run_configs SET name = ?, detect_ready = ?, updated_at = datetime('now')
             WHERE id = ? RETURNING *",
            params![name, detect_ready, id],
            RunConfig::from_row,
        )
    }

    pub fn delete_run_config(&self, config_set_id: i64, kind: &str) -> Result<()> {
        self.exec(
            "DELETE FROM run_configs WHERE config_set_id = ? AND kind = ?",
            params![config_set_id, kind],
        )?;
        Ok(())
    }

    pub fn update_run_config_mode(&self, mode: &str, id: i64) -> Result<Option<RunConfig>> {
        self.opt(
            "UPDATE run_configs SET mode = ?, updated_at = datetime('now') WHERE id = ? RETURNING *",
            params![mode, id],
            RunConfig::from_row,
        )
    }

    pub fn touch_run_config(&self, id: i64) -> Result<Option<RunConfig>> {
        self.opt(
            "UPDATE run_configs SET updated_at = datetime('now') WHERE id = ? RETURNING *",
            [id],
            RunConfig::from_row,
        )
    }

    pub fn list_run_commands(&self, run_config_id: i64) -> Result<Vec<RunCommand>> {
        self.many(
            "SELECT * FROM run_commands WHERE run_config_id = ? ORDER BY sort_order ASC, id ASC",
            [run_config_id],
            RunCommand::from_row,
        )
    }

    pub fn delete_run_commands(&self, run_config_id: i64) -> Result<()> {
        self.exec(
            "DELETE FROM run_commands WHERE run_config_id = ?",
            [run_config_id],
        )?;
        Ok(())
    }

    pub fn create_run_command(&self, a: &CreateRunCommandParams) -> Result<RunCommand> {
        self.one(
            "INSERT INTO run_commands (run_config_id, label, command, sort_order)
             VALUES (?, ?, ?, ?) RETURNING *",
            params![a.run_config_id, a.label, a.command, a.sort_order],
            RunCommand::from_row,
        )
    }

    // ---- settings ----------------------------------------------------------

    pub fn list_settings(&self) -> Result<Vec<AppSetting>> {
        self.many("SELECT * FROM app_settings", [], AppSetting::from_row)
    }

    pub fn get_setting(&self, key: &str) -> Result<Option<AppSetting>> {
        self.opt(
            "SELECT * FROM app_settings WHERE key = ?",
            [key],
            AppSetting::from_row,
        )
    }

    pub fn upsert_setting(&self, key: &str, value: &str) -> Result<()> {
        self.exec(
            "INSERT INTO app_settings (key, value) VALUES (?, ?)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value, updated_at = datetime('now')",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn delete_setting(&self, key: &str) -> Result<()> {
        self.exec("DELETE FROM app_settings WHERE key = ?", [key])?;
        Ok(())
    }

    // ---- ready URL patterns -----------------------------------------------

    pub fn list_ready_url_patterns(&self) -> Result<Vec<ReadyUrlPattern>> {
        self.many(
            "SELECT * FROM ready_url_patterns ORDER BY sort_order ASC, id ASC",
            [],
            ReadyUrlPattern::from_row,
        )
    }

    pub fn get_ready_url_pattern(&self, id: i64) -> Result<Option<ReadyUrlPattern>> {
        self.opt(
            "SELECT * FROM ready_url_patterns WHERE id = ?",
            [id],
            ReadyUrlPattern::from_row,
        )
    }

    pub fn max_ready_url_sort_order(&self) -> Result<i64> {
        self.one(
            "SELECT COALESCE(max(sort_order), -1) AS max_order FROM ready_url_patterns",
            [],
            |r| r.get(0),
        )
    }

    pub fn create_ready_url_pattern(
        &self,
        a: &CreateReadyUrlPatternParams,
    ) -> Result<ReadyUrlPattern> {
        self.one(
            "INSERT INTO ready_url_patterns (key, label, pattern, flags, sort_order)
             VALUES (?, ?, ?, ?, ?) RETURNING *",
            params![a.key, a.label, a.pattern, a.flags, a.sort_order],
            ReadyUrlPattern::from_row,
        )
    }

    pub fn update_ready_url_pattern(
        &self,
        label: &str,
        pattern: &str,
        flags: &str,
        id: i64,
    ) -> Result<Option<ReadyUrlPattern>> {
        self.opt(
            "UPDATE ready_url_patterns
             SET label = ?, pattern = ?, flags = ?, updated_at = datetime('now')
             WHERE id = ? RETURNING *",
            params![label, pattern, flags, id],
            ReadyUrlPattern::from_row,
        )
    }

    pub fn update_ready_url_pattern_seed(&self, a: &UpdateReadyUrlPatternSeedParams) -> Result<()> {
        self.exec(
            "UPDATE ready_url_patterns
             SET key = ?, label = ?, flags = ?, sort_order = ?, updated_at = datetime('now')
             WHERE id = ?",
            params![a.key, a.label, a.flags, a.sort_order, a.id],
        )?;
        Ok(())
    }

    pub fn delete_ready_url_pattern(&self, id: i64) -> Result<usize> {
        self.exec("DELETE FROM ready_url_patterns WHERE id = ?", [id])
    }

    // ---- blueprints --------------------------------------------------------

    pub fn list_blueprints(&self) -> Result<Vec<Blueprint>> {
        self.many(
            "SELECT * FROM blueprints ORDER BY name COLLATE NOCASE ASC",
            [],
            Blueprint::from_row,
        )
    }

    pub fn get_blueprint(&self, id: i64) -> Result<Option<Blueprint>> {
        self.opt(
            "SELECT * FROM blueprints WHERE id = ?",
            [id],
            Blueprint::from_row,
        )
    }

    pub fn create_blueprint(&self, a: &CreateBlueprintParams) -> Result<Blueprint> {
        self.one(
            "INSERT INTO blueprints (name, description, sample_name, create_folder, commands)
             VALUES (?, ?, ?, ?, ?) RETURNING *",
            params![
                a.name,
                a.description,
                a.sample_name,
                a.create_folder,
                a.commands
            ],
            Blueprint::from_row,
        )
    }

    pub fn update_blueprint(&self, a: &UpdateBlueprintParams) -> Result<Option<Blueprint>> {
        self.opt(
            "UPDATE blueprints
             SET name = ?, description = ?, sample_name = ?, create_folder = ?, commands = ?, updated_at = datetime('now')
             WHERE id = ? RETURNING *",
            params![
                a.name,
                a.description,
                a.sample_name,
                a.create_folder,
                a.commands,
                a.id
            ],
            Blueprint::from_row,
        )
    }

    pub fn delete_blueprint(&self, id: i64) -> Result<usize> {
        self.exec("DELETE FROM blueprints WHERE id = ?", [id])
    }

    // ---- worktree links ----------------------------------------------------

    pub fn list_worktree_links(&self, app_id: i64) -> Result<Vec<String>> {
        self.many(
            "SELECT path FROM worktree_links WHERE app_id = ? ORDER BY sort_order ASC, id ASC",
            [app_id],
            |r| r.get(0),
        )
    }

    pub fn delete_worktree_links(&self, app_id: i64) -> Result<()> {
        self.exec("DELETE FROM worktree_links WHERE app_id = ?", [app_id])?;
        Ok(())
    }

    pub fn create_worktree_link(&self, app_id: i64, path: &str, sort_order: i64) -> Result<()> {
        self.exec(
            "INSERT INTO worktree_links (app_id, path, sort_order) VALUES (?, ?, ?)",
            params![app_id, path, sort_order],
        )?;
        Ok(())
    }

    // ---- workspace shared config ------------------------------------------

    pub fn list_workspace_config_sets(&self, workspace_id: i64) -> Result<Vec<WorkspaceConfigSet>> {
        self.many(
            "SELECT * FROM workspace_config_sets WHERE workspace_id = ? ORDER BY name COLLATE NOCASE ASC",
            [workspace_id],
            WorkspaceConfigSet::from_row,
        )
    }

    pub fn get_workspace_config_set(&self, id: i64) -> Result<Option<WorkspaceConfigSet>> {
        self.opt(
            "SELECT * FROM workspace_config_sets WHERE id = ?",
            [id],
            WorkspaceConfigSet::from_row,
        )
    }

    pub fn create_workspace_config_set(
        &self,
        workspace_id: i64,
        name: &str,
    ) -> Result<WorkspaceConfigSet> {
        self.one(
            "INSERT INTO workspace_config_sets (workspace_id, name) VALUES (?, ?) RETURNING *",
            params![workspace_id, name],
            WorkspaceConfigSet::from_row,
        )
    }

    pub fn update_workspace_config_set(
        &self,
        name: &str,
        id: i64,
    ) -> Result<Option<WorkspaceConfigSet>> {
        self.opt(
            "UPDATE workspace_config_sets SET name = ?, updated_at = datetime('now') WHERE id = ? RETURNING *",
            params![name, id],
            WorkspaceConfigSet::from_row,
        )
    }

    pub fn delete_workspace_config_set(&self, id: i64) -> Result<usize> {
        self.exec("DELETE FROM workspace_config_sets WHERE id = ?", [id])
    }

    pub fn list_workspace_env_vars(
        &self,
        workspace_config_set_id: i64,
    ) -> Result<Vec<WorkspaceEnvVar>> {
        self.many(
            "SELECT * FROM workspace_env_vars WHERE workspace_config_set_id = ? ORDER BY key COLLATE NOCASE ASC",
            [workspace_config_set_id],
            WorkspaceEnvVar::from_row,
        )
    }

    pub fn get_workspace_env_var(&self, id: i64) -> Result<Option<WorkspaceEnvVar>> {
        self.opt(
            "SELECT * FROM workspace_env_vars WHERE id = ?",
            [id],
            WorkspaceEnvVar::from_row,
        )
    }

    pub fn create_workspace_env_var(
        &self,
        a: &CreateWorkspaceEnvVarParams,
    ) -> Result<WorkspaceEnvVar> {
        self.one(
            "INSERT INTO workspace_env_vars (workspace_config_set_id, key, value, private, options, selected)
             VALUES (?, ?, ?, ?, ?, ?) RETURNING *",
            params![
                a.workspace_config_set_id,
                a.key,
                a.value,
                a.private,
                a.options,
                a.selected
            ],
            WorkspaceEnvVar::from_row,
        )
    }

    pub fn update_workspace_env_var(
        &self,
        a: &UpdateWorkspaceEnvVarParams,
    ) -> Result<Option<WorkspaceEnvVar>> {
        self.opt(
            "UPDATE workspace_env_vars
             SET key = ?, value = ?, private = ?, options = ?, selected = ?, updated_at = datetime('now')
             WHERE id = ? RETURNING *",
            params![a.key, a.value, a.private, a.options, a.selected, a.id],
            WorkspaceEnvVar::from_row,
        )
    }

    pub fn delete_workspace_env_var(&self, id: i64) -> Result<usize> {
        self.exec("DELETE FROM workspace_env_vars WHERE id = ?", [id])
    }

    pub fn list_shared_usage_by_set(
        &self,
        workspace_config_set_id: i64,
    ) -> Result<Vec<SharedUsageRow>> {
        self.many(
            "SELECT ev.shared_var_id AS shared_var_id, cs.id AS config_set_id, cs.name AS config_set_name, a.id AS app_id, a.name AS app_name
             FROM env_vars ev
             JOIN config_sets cs ON cs.id = ev.config_set_id
             JOIN apps a ON a.id = cs.app_id
             WHERE ev.shared_var_id IN (SELECT id FROM workspace_env_vars WHERE workspace_config_set_id = ?)
             ORDER BY a.name COLLATE NOCASE ASC, cs.name COLLATE NOCASE ASC",
            [workspace_config_set_id],
            SharedUsageRow::from_row,
        )
    }

    pub fn list_apps_linked_to_shared_set(&self, shared_set_id: i64) -> Result<Vec<i64>> {
        self.many(
            "SELECT DISTINCT app_id FROM config_sets WHERE shared_set_id = ?",
            [shared_set_id],
            |r| r.get(0),
        )
    }

    pub fn list_shared_rename_conflicts(
        &self,
        shared_var_id: i64,
        key: &str,
    ) -> Result<Vec<SharedRenameConflictRow>> {
        self.many(
            "SELECT a.name AS app_name, cs.name AS config_set_name
             FROM env_vars lv
             JOIN config_sets cs ON cs.id = lv.config_set_id
             JOIN apps a ON a.id = cs.app_id
             WHERE lv.shared_var_id = ?
               AND EXISTS (SELECT 1 FROM env_vars o WHERE o.config_set_id = lv.config_set_id AND o.key = ? AND o.id <> lv.id)",
            params![shared_var_id, key],
            SharedRenameConflictRow::from_row,
        )
    }

    pub fn list_config_set_ids_linked_to_shared_set(&self, shared_set_id: i64) -> Result<Vec<i64>> {
        self.many(
            "SELECT id FROM config_sets WHERE shared_set_id = ?",
            [shared_set_id],
            |r| r.get(0),
        )
    }

    pub fn list_linked_shared_set_ids(&self) -> Result<Vec<i64>> {
        self.many(
            "SELECT DISTINCT shared_set_id FROM config_sets WHERE shared_set_id IS NOT NULL ORDER BY shared_set_id",
            [],
            |r| r.get(0),
        )
    }

    // ---- env providers -----------------------------------------------------

    pub fn get_app_env_provider(&self, app_set_id: i64) -> Result<Option<String>> {
        self.opt(
            "SELECT config FROM env_providers WHERE app_set_id = ?",
            [app_set_id],
            |r| r.get(0),
        )
    }

    pub fn get_shared_env_provider(&self, shared_set_id: i64) -> Result<Option<String>> {
        self.opt(
            "SELECT config FROM env_providers WHERE shared_set_id = ?",
            [shared_set_id],
            |r| r.get(0),
        )
    }

    pub fn save_app_env_provider(&self, app_set_id: i64, config: &str) -> Result<()> {
        self.exec(
            "INSERT INTO env_providers(app_set_id, config) VALUES (?, ?)
             ON CONFLICT(app_set_id) DO UPDATE SET config=excluded.config",
            params![app_set_id, config],
        )?;
        Ok(())
    }

    pub fn save_shared_env_provider(&self, shared_set_id: i64, config: &str) -> Result<()> {
        self.exec(
            "INSERT INTO env_providers(shared_set_id, config) VALUES (?, ?)
             ON CONFLICT(shared_set_id) DO UPDATE SET config=excluded.config",
            params![shared_set_id, config],
        )?;
        Ok(())
    }

    // ---- runner diagnostics ------------------------------------------------

    pub fn begin_runner_diagnostics(&self, a: &BeginRunnerDiagnosticsParams) -> Result<()> {
        self.exec(
            "INSERT INTO runner_diagnostics (app_id, session_id, snapshot) VALUES (?, ?, ?)
             ON CONFLICT(app_id) DO UPDATE SET session_id = excluded.session_id, snapshot = excluded.snapshot",
            params![a.app_id, a.session_id, a.snapshot],
        )?;
        Ok(())
    }

    pub fn save_runner_diagnostics(
        &self,
        snapshot: &str,
        app_id: i64,
        session_id: &str,
    ) -> Result<()> {
        self.exec(
            "UPDATE runner_diagnostics SET snapshot = ? WHERE app_id = ? AND session_id = ?",
            params![snapshot, app_id, session_id],
        )?;
        Ok(())
    }

    pub fn get_runner_diagnostics(&self, app_id: i64) -> Result<Option<String>> {
        self.opt(
            "SELECT snapshot FROM runner_diagnostics WHERE app_id = ?",
            [app_id],
            |r| r.get(0),
        )
    }

    // ---- notes -------------------------------------------------------------

    pub fn list_notes(&self, app_id: i64) -> Result<Vec<Note>> {
        self.many(
            "SELECT * FROM notes WHERE app_id = ? ORDER BY id DESC",
            [app_id],
            Note::from_row,
        )
    }

    pub fn get_note(&self, id: i64, app_id: i64) -> Result<Option<Note>> {
        self.opt(
            "SELECT * FROM notes WHERE id = ? AND app_id = ?",
            [id, app_id],
            Note::from_row,
        )
    }

    pub fn create_note(&self, a: &CreateNoteParams) -> Result<Note> {
        self.one(
            "INSERT INTO notes(app_id, title, content, items, image) VALUES (?, ?, ?, ?, ?) RETURNING *",
            params![a.app_id, a.title, a.content, a.items, a.image],
            Note::from_row,
        )
    }

    pub fn update_note(&self, a: &UpdateNoteParams) -> Result<Option<Note>> {
        self.opt(
            "UPDATE notes SET title = ?, content = ?, items = ?, image = ?, updated_at = datetime('now')
             WHERE id = ? AND app_id = ? RETURNING *",
            params![a.title, a.content, a.items, a.image, a.id, a.app_id],
            Note::from_row,
        )
    }

    pub fn delete_note(&self, id: i64, app_id: i64) -> Result<usize> {
        self.exec(
            "DELETE FROM notes WHERE id = ? AND app_id = ?",
            [id, app_id],
        )
    }
}
