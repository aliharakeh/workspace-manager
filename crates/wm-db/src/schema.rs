//! Schema creation and the explicit upgrades (port of `schema.go` and
//! `named_runs.go`).
//!
//! `schema.sql` is run on every start; it only creates what is missing. A
//! change to an existing table needs an upgrade here, run in the same order as
//! the Go code so a database upgraded by either implementation ends up equal.

use crate::error::Result;
use crate::logos;
use rusqlite::Connection;
use std::path::Path;

/// The same file sqlc reads. It moves into this crate at cutover.
pub const SCHEMA_SQL: &str = include_str!("../../../daemon/db/schema.sql");

/// Port of `applySchema`.
pub fn apply(conn: &Connection, data_dir: &Path) -> Result<()> {
    detach_blueprints(conn)?;
    add_run_config_kind(conn)?;
    add_app_sort_order(conn)?;
    add_workspace_order_and_pin(conn)?;
    add_workspace_color(conn)?;
    add_template_private(conn)?;
    rename_ai_flag_to_private(conn)?;
    add_app_exclude_from_start_all(conn)?;
    add_env_var_options(conn)?;
    add_shared_link_columns(conn)?;
    conn.execute_batch(SCHEMA_SQL)?;
    add_named_runs(conn)?;
    split_run_config(conn)?;
    restore_blueprints(conn)?;
    logos::move_workspace_logos_to_files(conn, data_dir)?;
    add_blueprint_sample_name(conn)
}

/// Runs `sql` (possibly several statements) in a transaction.
fn in_tx(conn: &Connection, sql: &str) -> Result<()> {
    let tx = conn.unchecked_transaction()?;
    tx.execute_batch(sql)?;
    tx.commit()?;
    Ok(())
}

/// Preserves existing commands and ids as development commands.
fn split_run_config(conn: &Connection) -> Result<()> {
    in_tx(
        conn,
        "UPDATE run_configs SET kind = 'dev' WHERE kind = 'run';",
    )
}

/// Upgrades a run_configs table created before build configs existed: its rows
/// become kind 'run' and the one-per-config-set unique index is dropped. Runs
/// before `SCHEMA_SQL`, which would otherwise index a column the old table
/// lacks.
fn add_run_config_kind(conn: &Connection) -> Result<()> {
    if table_columns(conn, "run_configs")?.is_empty() {
        return Ok(()); // fresh database: schema.sql creates the table with kind
    }
    if has_column(conn, "run_configs", "kind")? {
        return Ok(());
    }
    conn.execute_batch(
        "ALTER TABLE run_configs ADD COLUMN kind text DEFAULT 'run' NOT NULL;
         DROP INDEX IF EXISTS run_configs_config_set_id_unique;",
    )?;
    Ok(())
}

/// Upgrades an apps table created before apps could be reordered. Apps used to
/// be listed by name, so each workspace's apps are numbered in that order.
fn add_app_sort_order(conn: &Connection) -> Result<()> {
    if table_columns(conn, "apps")?.is_empty() {
        return Ok(());
    }
    if has_column(conn, "apps", "sort_order")? {
        return Ok(());
    }
    conn.execute_batch(
        "ALTER TABLE apps ADD COLUMN sort_order integer DEFAULT 0 NOT NULL;
         UPDATE apps SET sort_order = (
           SELECT count(*) FROM apps b
           WHERE b.workspace_id = apps.workspace_id
             AND (b.name COLLATE NOCASE < apps.name COLLATE NOCASE
                  OR (b.name COLLATE NOCASE = apps.name COLLATE NOCASE AND b.id < apps.id))
         );",
    )?;
    Ok(())
}

/// Upgrades a workspaces table created before workspaces could be colored.
fn add_workspace_color(conn: &Connection) -> Result<()> {
    if table_columns(conn, "workspaces")?.is_empty() {
        return Ok(());
    }
    if has_column(conn, "workspaces", "color")? {
        return Ok(());
    }
    conn.execute_batch("ALTER TABLE workspaces ADD COLUMN color text")?;
    Ok(())
}

/// The column the private flag replaced. It meant the opposite: true was
/// visible to agents.
const LEGACY_AI_FLAG: &str = "include_in_ai";

/// Upgrades a templates table created before templates could be private.
/// Existing templates stay visible to agents. A table that still has the older
/// include_in_ai column is handled by `rename_ai_flag_to_private`.
fn add_template_private(conn: &Connection) -> Result<()> {
    let cols = table_columns(conn, "templates")?;
    if cols.is_empty() {
        return Ok(());
    }
    if cols.iter().any(|c| c == "private" || c == LEGACY_AI_FLAG) {
        return Ok(());
    }
    conn.execute_batch("ALTER TABLE templates ADD COLUMN private integer DEFAULT false NOT NULL")?;
    Ok(())
}

/// Upgrades the tables that still carry the earlier include_in_ai flag
/// (true = visible to agents) to private (true = hidden): the value is
/// inverted. A no-op once the column is gone.
fn rename_ai_flag_to_private(conn: &Connection) -> Result<()> {
    for table in ["env_vars", "templates", "workspace_env_vars"] {
        if !has_column(conn, table, LEGACY_AI_FLAG)? {
            continue;
        }
        conn.execute_batch(&format!(
            "ALTER TABLE {table} ADD COLUMN private integer DEFAULT false NOT NULL;
             UPDATE {table} SET private = CASE WHEN {LEGACY_AI_FLAG} = 0 THEN 1 ELSE 0 END;
             ALTER TABLE {table} DROP COLUMN {LEGACY_AI_FLAG};"
        ))?;
    }
    Ok(())
}

/// Upgrades an env_vars table created before variables could have options.
fn add_env_var_options(conn: &Connection) -> Result<()> {
    if table_columns(conn, "env_vars")?.is_empty() {
        return Ok(());
    }
    if has_column(conn, "env_vars", "options")? {
        return Ok(());
    }
    conn.execute_batch(
        "ALTER TABLE env_vars ADD COLUMN options text DEFAULT '[]' NOT NULL;
         ALTER TABLE env_vars ADD COLUMN selected text DEFAULT '' NOT NULL;",
    )?;
    Ok(())
}

/// Upgrades config_sets and env_vars tables created before workspaces had
/// shared config. Runs before `SCHEMA_SQL`, which indexes
/// env_vars.shared_var_id. A column can only reference a table that exists, so
/// the two workspace tables are created here first.
fn add_shared_link_columns(conn: &Connection) -> Result<()> {
    if table_columns(conn, "env_vars")?.is_empty() {
        return Ok(()); // fresh database: schema.sql creates everything
    }
    let has_var = has_column(conn, "env_vars", "shared_var_id")?;
    let has_set = has_column(conn, "config_sets", "shared_set_id")?;
    if has_var && has_set {
        return Ok(());
    }
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS workspace_config_sets (
           id integer PRIMARY KEY AUTOINCREMENT NOT NULL,
           workspace_id integer NOT NULL,
           name text NOT NULL,
           created_at text DEFAULT (datetime('now')) NOT NULL,
           updated_at text DEFAULT (datetime('now')) NOT NULL,
           FOREIGN KEY (workspace_id) REFERENCES workspaces (id) ON DELETE cascade
         );
         CREATE TABLE IF NOT EXISTS workspace_env_vars (
           id integer PRIMARY KEY AUTOINCREMENT NOT NULL,
           workspace_config_set_id integer NOT NULL,
           key text NOT NULL,
           value text DEFAULT '' NOT NULL,
           private integer DEFAULT false NOT NULL,
           options text DEFAULT '[]' NOT NULL,
           selected text DEFAULT '' NOT NULL,
           created_at text DEFAULT (datetime('now')) NOT NULL,
           updated_at text DEFAULT (datetime('now')) NOT NULL,
           FOREIGN KEY (workspace_config_set_id) REFERENCES workspace_config_sets (id) ON DELETE cascade
         );",
    )?;
    if !has_set {
        conn.execute_batch(
            "ALTER TABLE config_sets ADD COLUMN shared_set_id integer REFERENCES workspace_config_sets (id) ON DELETE set null",
        )?;
    }
    if !has_var {
        conn.execute_batch(
            "ALTER TABLE env_vars ADD COLUMN shared_var_id integer REFERENCES workspace_env_vars (id) ON DELETE cascade",
        )?;
    }
    Ok(())
}

/// Upgrades a blueprints table created before the sample_name column existed.
fn add_blueprint_sample_name(conn: &Connection) -> Result<()> {
    if has_column(conn, "blueprints", "sample_name")? {
        return Ok(());
    }
    conn.execute_batch("ALTER TABLE blueprints ADD COLUMN sample_name text DEFAULT '' NOT NULL")?;
    Ok(())
}

/// The column names of `table` (empty when the table does not exist).
pub fn table_columns(conn: &Connection, table: &str) -> Result<Vec<String>> {
    let mut st = conn.prepare("SELECT name FROM pragma_table_info(?)")?;
    let rows = st.query_map([table], |r| r.get::<_, String>(0))?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn has_column(conn: &Connection, table: &str, column: &str) -> Result<bool> {
    Ok(table_columns(conn, table)?.iter().any(|c| c == column))
}

/// Blueprints used to belong to a workspace. SQLite cannot drop a NOT NULL
/// column in place, so an old table is renamed out of the way before
/// `SCHEMA_SQL` creates the new one, then `restore_blueprints` copies the rows.
fn detach_blueprints(conn: &Connection) -> Result<()> {
    if !has_column(conn, "blueprints", "workspace_id")? {
        return Ok(());
    }
    if !table_columns(conn, "blueprints_old")?.is_empty() {
        return Ok(()); // an interrupted attempt; restore_blueprints finishes it
    }
    conn.execute_batch(
        "ALTER TABLE blueprints RENAME TO blueprints_old;
         DROP INDEX IF EXISTS idx_blueprints_workspace_id;
         DROP INDEX IF EXISTS blueprints_workspace_id_name_unique;",
    )?;
    Ok(())
}

/// Copies rows from blueprints_old into the new table. Names are now unique
/// across all blueprints, so later duplicates get their id appended.
fn restore_blueprints(conn: &Connection) -> Result<()> {
    if table_columns(conn, "blueprints_old")?.is_empty() {
        return Ok(());
    }
    in_tx(
        conn,
        "INSERT INTO blueprints (name, description, create_folder, commands, created_at, updated_at)
         SELECT
           CASE WHEN o.id = (SELECT MIN(o2.id) FROM blueprints_old o2 WHERE o2.name = o.name)
                THEN o.name ELSE o.name || ' (' || o.id || ')' END,
           o.description, o.create_folder, o.commands, o.created_at, o.updated_at
         FROM blueprints_old o ORDER BY o.id;
         DROP TABLE blueprints_old;",
    )
}

/// Upgrades a workspaces table created before workspaces could be reordered or
/// pinned. They were listed by name, so they are numbered in that order; none
/// starts pinned.
fn add_workspace_order_and_pin(conn: &Connection) -> Result<()> {
    if table_columns(conn, "workspaces")?.is_empty() {
        return Ok(());
    }
    if !has_column(conn, "workspaces", "sort_order")? {
        conn.execute_batch(
            "ALTER TABLE workspaces ADD COLUMN sort_order integer DEFAULT 0 NOT NULL;
             UPDATE workspaces SET sort_order = (
               SELECT count(*) FROM workspaces b
               WHERE b.name COLLATE NOCASE < workspaces.name COLLATE NOCASE
                  OR (b.name COLLATE NOCASE = workspaces.name COLLATE NOCASE AND b.id < workspaces.id)
             );",
        )?;
    }
    if has_column(conn, "workspaces", "pinned")? {
        return Ok(());
    }
    conn.execute_batch("ALTER TABLE workspaces ADD COLUMN pinned integer DEFAULT false NOT NULL")?;
    Ok(())
}

/// Upgrades an apps table created before apps could be left out of a
/// workspace's "Start all". Existing apps stay included.
fn add_app_exclude_from_start_all(conn: &Connection) -> Result<()> {
    if table_columns(conn, "apps")?.is_empty() {
        return Ok(());
    }
    if has_column(conn, "apps", "exclude_from_start_all")? {
        return Ok(());
    }
    conn.execute_batch(
        "ALTER TABLE apps ADD COLUMN exclude_from_start_all integer DEFAULT 0 NOT NULL",
    )?;
    Ok(())
}

// ---- named run configurations (named_runs.go) ------------------------------

/// Upgrades in place so command/configuration ids and execution order survive.
/// The backup is durable before any rows are changed and is never overwritten.
pub fn add_named_runs(conn: &Connection) -> Result<()> {
    if table_columns(conn, "run_configs")?.is_empty() {
        return Ok(());
    }
    if has_column(conn, "run_configs", "name")? {
        return Ok(());
    }
    backup_run_configs(conn)
        .map_err(|e| crate::Error::msg(format!("back up run configurations: {e}")))?;
    in_tx(
        conn,
        "ALTER TABLE run_configs ADD COLUMN name text DEFAULT '' NOT NULL;
         ALTER TABLE run_configs ADD COLUMN detect_ready integer DEFAULT false NOT NULL;
         UPDATE run_configs SET detect_ready = kind IN ('dev', 'prod', 'run');
         UPDATE run_configs SET name = CASE kind
           WHEN 'run' THEN 'Dev' WHEN 'dev' THEN 'Dev' WHEN 'prod' THEN 'Prod'
           WHEN 'build' THEN 'Build' WHEN 'setup' THEN 'Setup' ELSE kind END
         WHERE EXISTS (SELECT 1 FROM run_commands WHERE run_config_id = run_configs.id);",
    )
}

/// Dumps a query as a list of `{column: value}` objects (Go: maps of `any`).
fn dump_rows(conn: &Connection, query: &str) -> Result<serde_json::Value> {
    use rusqlite::types::ValueRef;
    use serde_json::{Map, Value};
    let mut st = conn.prepare(query)?;
    let names: Vec<String> = st.column_names().map(str::to_string).collect();
    let mut rows = st.query([])?;
    let mut items = Vec::new();
    while let Some(row) = rows.next()? {
        let mut item = Map::new();
        for (i, name) in names.iter().enumerate() {
            let v = match row.get_ref(i)? {
                ValueRef::Null => Value::Null,
                ValueRef::Integer(n) => Value::from(n),
                ValueRef::Real(f) => Value::from(f),
                ValueRef::Text(t) => Value::String(String::from_utf8_lossy(t).into_owned()),
                ValueRef::Blob(b) => Value::String(String::from_utf8_lossy(b).into_owned()),
            };
            item.insert(name.clone(), v);
        }
        items.push(Value::Object(item));
    }
    Ok(Value::Array(items))
}

fn backup_run_configs(conn: &Connection) -> Result<()> {
    let filename: String = conn.query_row(
        "SELECT file FROM pragma_database_list WHERE name = 'main'",
        [],
        |r| r.get(0),
    )?;
    // In-memory databases are used by migration tests and have no durable data.
    if filename.is_empty() {
        return Ok(());
    }
    let created_at: String =
        conn.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%SZ', 'now')", [], |r| {
            r.get(0)
        })?;
    // Keys end up sorted, as Go's map encoding sorts them.
    let mut backup = std::collections::BTreeMap::new();
    backup.insert("version", serde_json::Value::from(1));
    backup.insert("created_at", serde_json::Value::String(created_at));
    for (key, query) in [
        ("run_configs", "SELECT * FROM run_configs ORDER BY id"),
        (
            "run_commands",
            "SELECT * FROM run_commands ORDER BY run_config_id, sort_order, id",
        ),
        (
            "config_sets",
            "SELECT id, app_id, name FROM config_sets ORDER BY id",
        ),
        (
            "apps",
            "SELECT id, workspace_id, name, project_path FROM apps ORDER BY id",
        ),
    ] {
        backup.insert(key, dump_rows(conn, query)?);
    }
    let dir = Path::new(&filename)
        .parent()
        .unwrap_or(Path::new("."))
        .join("backups");
    create_private_dir(&dir)?;
    let mut file = tempfile::Builder::new()
        .prefix("run-configs-before-named-")
        .suffix(".json")
        .tempfile_in(&dir)?;
    let mut text =
        serde_json::to_string_pretty(&backup).map_err(|e| crate::Error::msg(e.to_string()))?;
    text.push('\n');
    {
        use std::io::Write;
        file.write_all(text.as_bytes())?;
        file.as_file().sync_all()?;
    }
    file.keep().map_err(|e| e.error)?;
    Ok(())
}

pub(crate) fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(dir)
    }
}
