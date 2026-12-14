//! Ports of `daemon/db/*_test.go`, plus unit tests for the helpers.

use crate::schema::{apply, has_column, table_columns};
use crate::{Db, Q, RunSaveInput, logos};
use rusqlite::Connection;
use serde_json::json;
use std::path::Path;
use wm_api::types as t;

/// An in-memory database (no schema yet) and a data folder for logos.
fn mem() -> (Connection, tempfile::TempDir) {
    (
        Connection::open_in_memory().unwrap(),
        tempfile::tempdir().unwrap(),
    )
}

fn apply_twice(conn: &Connection, dir: &Path) {
    for i in 0..2 {
        apply(conn, dir).unwrap_or_else(|e| panic!("apply #{}: {e}", i + 1));
    }
}

#[test]
fn apply_schema_makes_blueprints_global() {
    let (conn, dir) = mem();
    // Shape of the table when blueprints still belonged to a workspace.
    conn.execute_batch(
        r#"
        CREATE TABLE workspaces (id integer PRIMARY KEY AUTOINCREMENT NOT NULL, name text NOT NULL, icon text,
          created_at text DEFAULT (datetime('now')) NOT NULL, updated_at text DEFAULT (datetime('now')) NOT NULL);
        CREATE TABLE blueprints (
          id integer PRIMARY KEY AUTOINCREMENT NOT NULL, workspace_id integer NOT NULL, name text NOT NULL,
          description text DEFAULT '' NOT NULL, create_folder integer DEFAULT true NOT NULL,
          commands text DEFAULT '[]' NOT NULL, created_at text DEFAULT (datetime('now')) NOT NULL,
          updated_at text DEFAULT (datetime('now')) NOT NULL,
          FOREIGN KEY (workspace_id) REFERENCES workspaces (id) ON DELETE cascade);
        CREATE INDEX idx_blueprints_workspace_id ON blueprints (workspace_id);
        CREATE UNIQUE INDEX blueprints_workspace_id_name_unique ON blueprints (workspace_id, name);
        INSERT INTO workspaces (name) VALUES ('a'), ('b');
        INSERT INTO blueprints (workspace_id, name, commands) VALUES
          (1, 'Vite', '[{"label":null,"command":"bun install"}]'), (2, 'Vite', '[]'), (2, 'Api', '[]');"#,
    )
    .unwrap();
    apply_twice(&conn, dir.path());
    assert!(!has_column(&conn, "blueprints", "workspace_id").unwrap());
    assert!(table_columns(&conn, "blueprints_old").unwrap().is_empty());
    let mut st = conn
        .prepare("SELECT name, commands FROM blueprints ORDER BY id")
        .unwrap();
    let rows: Vec<(String, String)> = st
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let names: Vec<&str> = rows.iter().map(|r| r.0.as_str()).collect();
    assert_eq!(names, ["Vite", "Vite (2)", "Api"]);
    assert_eq!(rows[0].1, r#"[{"label":null,"command":"bun install"}]"#);
    // New inserts work without a workspace.
    conn.execute("INSERT INTO blueprints (name) VALUES ('Fresh')", [])
        .unwrap();
}

#[test]
fn apply_schema_adds_run_config_kind() {
    let (conn, dir) = mem();
    // Shape of run_configs before build configs existed.
    conn.execute_batch(
        r#"
        CREATE TABLE run_configs (
          id integer PRIMARY KEY AUTOINCREMENT NOT NULL, config_set_id integer NOT NULL,
          mode text DEFAULT 'parallel' NOT NULL, created_at text DEFAULT (datetime('now')) NOT NULL,
          updated_at text DEFAULT (datetime('now')) NOT NULL);
        CREATE UNIQUE INDEX run_configs_config_set_id_unique ON run_configs (config_set_id);
        INSERT INTO run_configs (config_set_id, mode) VALUES (1, 'sequential');"#,
    )
    .unwrap();
    apply_twice(&conn, dir.path());
    let (kind, mode): (String, String) = conn
        .query_row(
            "SELECT kind, mode FROM run_configs WHERE config_set_id = 1 AND kind != 'prod'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!((kind.as_str(), mode.as_str()), ("dev", "sequential"));
    // A config set can now hold a build config next to its run config, but
    // only one of each.
    conn.execute(
        "INSERT INTO run_configs (config_set_id, kind) VALUES (1, 'build')",
        [],
    )
    .expect("build config next to run config");
    assert!(
        conn.execute(
            "INSERT INTO run_configs (config_set_id, kind) VALUES (1, 'build')",
            []
        )
        .is_err(),
        "a second build config for one config set should be rejected"
    );
}

#[test]
fn apply_schema_adds_blueprint_sample_name() {
    let (conn, dir) = mem();
    // Shape of the global blueprints table before sample_name existed.
    conn.execute_batch(
        r#"
        CREATE TABLE blueprints (
          id integer PRIMARY KEY AUTOINCREMENT NOT NULL, name text NOT NULL,
          description text DEFAULT '' NOT NULL, create_folder integer DEFAULT true NOT NULL,
          commands text DEFAULT '[]' NOT NULL, created_at text DEFAULT (datetime('now')) NOT NULL,
          updated_at text DEFAULT (datetime('now')) NOT NULL);
        CREATE UNIQUE INDEX blueprints_name_unique ON blueprints (name);
        INSERT INTO blueprints (name, commands) VALUES ('Vite', '[{"label":null,"command":"bun install"}]');"#,
    )
    .unwrap();
    apply_twice(&conn, dir.path());
    let (name, sample, commands): (String, String, String) = conn
        .query_row(
            "SELECT name, sample_name, commands FROM blueprints",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(name, "Vite");
    assert_eq!(sample, "");
    assert_eq!(commands, r#"[{"label":null,"command":"bun install"}]"#);
}

#[test]
fn apply_schema_is_idempotent() {
    let (conn, dir) = mem();
    apply_twice(&conn, dir.path());
    let n: i64 = conn
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name IN
             ('workspaces','apps','config_sets','env_vars','templates','run_configs','run_commands','app_settings','ready_url_patterns')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(n, 9);
}

#[test]
fn apply_schema_adds_app_sort_order() {
    let (conn, dir) = mem();
    // Shape of apps before they could be reordered, when they were listed by name.
    conn.execute_batch(
        r#"
        CREATE TABLE apps (
          id integer PRIMARY KEY AUTOINCREMENT NOT NULL, workspace_id integer NOT NULL, name text NOT NULL,
          project_path text NOT NULL, active_config_set_id integer,
          created_at text DEFAULT (datetime('now')) NOT NULL, updated_at text DEFAULT (datetime('now')) NOT NULL);
        INSERT INTO apps (workspace_id, name, project_path) VALUES
          (1, 'web', '.'), (1, 'Api', '.'), (2, 'zeta', '.'), (1, 'docs', '.'), (2, 'alpha', '.');"#,
    )
    .unwrap();
    apply_twice(&conn, dir.path());
    let mut st = conn
        .prepare("SELECT workspace_id, name FROM apps ORDER BY workspace_id, sort_order")
        .unwrap();
    let got: Vec<String> = st
        .query_map([], |r| {
            Ok(format!(
                "{}:{}",
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?
            ))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(got, ["1:Api", "1:docs", "1:web", "2:alpha", "2:zeta"]);
}

#[test]
fn reorder_apps() {
    let (conn, dir) = mem();
    apply(&conn, dir.path()).unwrap();
    let q = Q::new(&conn, dir.path());
    let ws = q.create_workspace_t("w", None, None).unwrap();
    let other = q.create_workspace_t("other", None, None).unwrap();
    let ids: Vec<i64> = ["b", "c", "a"]
        .iter()
        .map(|n| q.create_app_t(ws.id, n, ".").unwrap().id)
        .collect();
    let foreign = q.create_app_t(other.id, "x", ".").unwrap();
    let names = || -> String {
        q.list_apps_by_workspace_t(ws.id)
            .unwrap()
            .iter()
            .map(|a| a.name.clone())
            .collect()
    };
    // New apps go to the end, not into name order.
    assert_eq!(names(), "bca");
    q.reorder_apps_t(ws.id, &[ids[2], ids[0], ids[1]]).unwrap();
    assert_eq!(names(), "abc");
    for bad in [
        vec![ids[0]],
        vec![ids[0], ids[0], ids[1]],
        vec![ids[0], ids[1], foreign.id],
    ] {
        assert!(
            q.reorder_apps_t(ws.id, &bad).is_err(),
            "order {bad:?} should be rejected"
        );
    }
    assert_eq!(names(), "abc", "a rejected order changed the list");
}

#[test]
fn apply_schema_adds_workspace_color() {
    let (conn, dir) = mem();
    // Shape of workspaces before they could be colored.
    conn.execute_batch(
        r#"
        CREATE TABLE workspaces (id integer PRIMARY KEY AUTOINCREMENT NOT NULL, name text NOT NULL, icon text,
          created_at text DEFAULT (datetime('now')) NOT NULL, updated_at text DEFAULT (datetime('now')) NOT NULL);
        INSERT INTO workspaces (name) VALUES ('a');"#,
    )
    .unwrap();
    apply_twice(&conn, dir.path());
    let color: Option<String> = conn
        .query_row("SELECT color FROM workspaces WHERE name = 'a'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(color, None, "existing workspace should have no color");
}

#[test]
fn apply_schema_adds_workspace_order_and_pin() {
    let (conn, dir) = mem();
    // Shape of workspaces before they could be reordered or pinned.
    conn.execute_batch(
        r#"
        CREATE TABLE workspaces (id integer PRIMARY KEY AUTOINCREMENT NOT NULL, name text NOT NULL, icon text, color text,
          created_at text DEFAULT (datetime('now')) NOT NULL, updated_at text DEFAULT (datetime('now')) NOT NULL);
        INSERT INTO workspaces (name) VALUES ('web'), ('Api'), ('docs');"#,
    )
    .unwrap();
    apply_twice(&conn, dir.path());
    let q = Q::new(&conn, dir.path());
    let mut got = String::new();
    for w in q.list_workspaces_t().unwrap() {
        got += &format!("{},", w.name);
        assert!(!w.pinned, "{} starts pinned", w.name);
    }
    assert_eq!(got, "Api,docs,web,");
}

#[test]
fn reorder_and_pin_workspaces() {
    let (conn, dir) = mem();
    apply(&conn, dir.path()).unwrap();
    let q = Q::new(&conn, dir.path());
    let ids: Vec<i64> = ["b", "c", "a"]
        .iter()
        .map(|n| q.create_workspace_t(n, None, None).unwrap().id)
        .collect();
    let names = || -> String {
        q.list_workspaces_t()
            .unwrap()
            .iter()
            .map(|w| w.name.clone())
            .collect()
    };
    assert_eq!(names(), "bca");
    q.reorder_workspaces_t(&[ids[2], ids[0], ids[1]]).unwrap();
    assert_eq!(names(), "abc");
    for bad in [
        vec![ids[0]],
        vec![ids[0], ids[0], ids[1]],
        vec![ids[0], ids[1], 999],
    ] {
        assert!(
            q.reorder_workspaces_t(&bad).is_err(),
            "order {bad:?} should be rejected"
        );
    }
    assert_eq!(names(), "abc", "a rejected order changed the list");
    assert!(q.set_workspace_pinned_t(ids[1], true).unwrap().pinned);
    assert!(!q.set_workspace_pinned_t(ids[1], false).unwrap().pinned);
    assert!(
        q.set_workspace_pinned_t(999, true).is_err(),
        "pinning a missing workspace should fail"
    );
}

#[test]
fn apply_schema_adds_shared_link_columns() {
    let (conn, dir) = mem();
    // Shape of config_sets and env_vars before workspaces had shared config.
    conn.execute_batch(
        r#"
        CREATE TABLE config_sets (
          id integer PRIMARY KEY AUTOINCREMENT NOT NULL, app_id integer NOT NULL, name text NOT NULL,
          created_at text DEFAULT (datetime('now')) NOT NULL, updated_at text DEFAULT (datetime('now')) NOT NULL);
        CREATE TABLE env_vars (
          id integer PRIMARY KEY AUTOINCREMENT NOT NULL, config_set_id integer NOT NULL, key text NOT NULL,
          value text DEFAULT '' NOT NULL, include_in_ai integer DEFAULT true NOT NULL,
          options text DEFAULT '[]' NOT NULL, selected text DEFAULT '' NOT NULL,
          created_at text DEFAULT (datetime('now')) NOT NULL, updated_at text DEFAULT (datetime('now')) NOT NULL);
        INSERT INTO config_sets (app_id, name) VALUES (1, 'Default');
        INSERT INTO env_vars (config_set_id, key, value) VALUES (1, 'PORT', '3000');
        INSERT INTO env_vars (config_set_id, key, value, include_in_ai) VALUES (1, 'SECRET', 'x', 0);"#,
    )
    .unwrap();
    apply_twice(&conn, dir.path());
    let (port, shared): (String, Option<i64>) = conn
        .query_row(
            "SELECT value, shared_var_id FROM env_vars WHERE key = 'PORT'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert!(
        port == "3000" && shared.is_none(),
        "existing variable not preserved as a plain row"
    );
    // include_in_ai (true = visible) became private (true = hidden): inverted.
    let private = |key: &str| -> i64 {
        conn.query_row("SELECT private FROM env_vars WHERE key = ?", [key], |r| {
            r.get(0)
        })
        .unwrap()
    };
    assert_eq!((private("PORT"), private("SECRET")), (0, 1));
    assert!(!has_column(&conn, "env_vars", "include_in_ai").unwrap());
    let linked: Option<i64> = conn
        .query_row(
            "SELECT shared_set_id FROM config_sets WHERE id = 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(linked, None, "existing config set should start unlinked");
    for table in ["workspace_config_sets", "workspace_env_vars"] {
        assert!(
            !table_columns(&conn, table).unwrap().is_empty(),
            "{table} missing after upgrade"
        );
    }
}

#[test]
fn run_config_migration_and_copy() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open_in(dir.path()).unwrap();
    db.with(|q| {
        let ws = q.create_workspace_t("ws", None, None)?;
        let app_dir = tempfile::tempdir().unwrap();
        let app = q.create_app_t(ws.id, "app", &app_dir.path().to_string_lossy())?;
        let source = q.resolve_active(app.id)?;
        let dev = q.upsert_run_config(
            source.id,
            t::KIND_DEV,
            Some("sequential"),
            Some(&[t::RunCommandInput {
                label: None,
                command: "npm run dev".into(),
            }]),
        )?;
        // Recreate a legacy run row, including its original command ids.
        q.conn()
            .execute("UPDATE run_configs SET kind = 'run' WHERE id = ?", [dev.id])?;
        q.conn().execute(
            "DELETE FROM run_configs WHERE config_set_id = ? AND kind = 'prod'",
            [source.id],
        )?;
        for _ in 0..2 {
            apply(q.conn(), q.data_dir())?;
        }
        let detail = q.config_set_detail_t(&source)?;
        let d = detail.dev_config.as_ref().expect("dev not preserved");
        assert!(
            d.id == dev.id
                && d.mode == "sequential"
                && d.commands.len() == 1
                && d.commands[0].id == dev.commands[0].id,
            "dev not preserved: {d:?}"
        );
        assert!(
            detail.prod_config.is_none(),
            "migration must not create prod"
        );
        q.upsert_run_config(
            source.id,
            t::KIND_PROD,
            None,
            Some(&[t::RunCommandInput {
                label: None,
                command: "npm start".into(),
            }]),
        )?;
        apply(q.conn(), q.data_dir())?;
        let target = q.create_config_set_t(app.id, "copy")?;
        q.copy_from(
            source.id,
            target.id,
            Some(&t::CopyParts {
                env: Some(json!(false)),
                templates: Some(json!(false)),
                dev: Some(json!(false)),
                prod: Some(json!(true)),
                build: Some(json!(false)),
                setup: Some(json!(false)),
                ..Default::default()
            }),
        )?;
        let copy = q.config_set_detail_t(&target)?;
        let prod = copy.prod_config.as_ref().unwrap();
        assert!(
            copy.dev_config.is_none()
                && prod.commands.len() == 1
                && prod.commands[0].command == "npm start",
            "prod-only copy: {copy:?}"
        );
        q.copy_from(source.id, target.id, None)?;
        let copy = q.config_set_detail_t(&target)?;
        assert_eq!(copy.dev_config.unwrap().commands.len(), 1);
        assert_eq!(copy.prod_config.unwrap().commands.len(), 1);
        Ok(())
    })
    .unwrap();
}

// ---- logos -----------------------------------------------------------------

const PNG: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";

#[test]
fn move_workspace_logos_to_files() {
    let (conn, dir) = mem();
    apply(&conn, dir.path()).unwrap();
    // Values an earlier build may have left in icon: an inline data URL, a
    // stray word, and a data URL that is not an image.
    conn.execute(
        "INSERT INTO workspaces (name, icon) VALUES ('a', ?), ('b', 'rocket'), ('c', 'data:image/png;base64,aGk='), ('d', NULL)",
        [PNG],
    )
    .unwrap();
    apply_twice(&conn, dir.path()); // a second run leaves stored names alone
    let mut st = conn.prepare("SELECT name, icon FROM workspaces").unwrap();
    let icons: std::collections::HashMap<String, Option<String>> = st
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let a = icons["a"]
        .as_deref()
        .expect("a data URL should become a logo file name");
    assert!(logos::is_logo_name(a));
    assert!(logos::logo_dir(dir.path()).join(a).exists(), "logo file");
    for n in ["b", "c", "d"] {
        assert!(
            icons[n].is_none(),
            "{n}: an unusable icon should be cleared"
        );
    }
    assert_eq!(
        std::fs::read_dir(logos::logo_dir(dir.path()))
            .unwrap()
            .count(),
        1,
        "only one logo file should be written"
    );
}

#[test]
fn logo_helpers() {
    let dir = tempfile::tempdir().unwrap();
    assert!(logos::is_logo_name("logo-123.png"));
    for bad in [
        "",
        "x.png",
        "logo-/a.png",
        "../logo-1.png",
        "sub/logo-1.png",
    ] {
        assert!(!logos::is_logo_name(bad), "{bad:?}");
    }
    assert!(logos::decode_logo_data("data:image/png,xx").is_err());
    assert!(logos::decode_logo_data("").is_err());
    assert!(logos::decode_logo_data("!!!").is_err());
    let data = logos::decode_logo_data(PNG).unwrap();
    assert_eq!(&data[1..4], b"PNG");
    let name = logos::store_logo(dir.path(), &data).unwrap();
    assert!(
        name.starts_with("logo-") && name.ends_with(".png"),
        "{name}"
    );
    let url = logos::read_logo_data_url(dir.path(), Some(&name)).unwrap();
    assert!(url.starts_with("data:image/png;base64,"));
    assert_eq!(logos::read_logo_data_url(dir.path(), None).unwrap(), "");
    assert!(logos::store_logo(dir.path(), b"not an image").is_err());
    logos::remove_logo(dir.path(), &name).unwrap();
    logos::remove_logo(dir.path(), &name).unwrap(); // already gone
    assert!(logos::remove_logo(dir.path(), "../evil").is_err());
}

// ---- named runs ------------------------------------------------------------

#[test]
fn named_runs_migration_preserves_data_and_backs_up() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open_in(dir.path()).unwrap();
    let app_dir = tempfile::tempdir().unwrap();
    let (set_id, cfg) = db
        .with(|q| {
            let ws = q.create_workspace_t("workspace", None, None)?;
            let app = q.create_app_t(ws.id, "app", &app_dir.path().to_string_lossy())?;
            let set = q.resolve_active(app.id)?;
            let cfg = q.upsert_run_config(
                set.id,
                "dev",
                Some("sequential"),
                Some(&[
                    t::RunCommandInput { label: None, command: "echo first".into() },
                    t::RunCommandInput { label: None, command: "echo second".into() },
                ]),
            )?;
            // Recreate the schema immediately before named configurations.
            q.conn().execute_batch(
                "ALTER TABLE run_configs DROP COLUMN name; ALTER TABLE run_configs DROP COLUMN detect_ready;",
            )?;
            Ok((set.id, cfg))
        })
        .unwrap();
    db.close().unwrap();
    let db = Db::open_in(dir.path()).unwrap();
    let configs = db.with(|q| q.list_run_configs_t(set_id)).unwrap();
    assert_eq!(configs.len(), 1, "{configs:?}");
    let got = &configs[0];
    assert!(
        got.id == cfg.id
            && got.name == "Dev"
            && got.detect_ready
            && got.mode == "sequential"
            && got.commands.len() == 2
            && got.commands[0].id == cfg.commands[0].id
            && got.commands[1].command == "echo second",
        "migration lost data: {got:?}"
    );
    let pattern = dir
        .path()
        .join("backups")
        .join("run-configs-before-named-*.json");
    let files: Vec<_> = std::fs::read_dir(dir.path().join("backups"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(
        files.len(),
        1,
        "backups for {}: {files:?}",
        pattern.display()
    );
    let raw = std::fs::read_to_string(&files[0]).unwrap();
    let backup: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(backup["version"], 1);
    assert_eq!(backup["run_configs"].as_array().unwrap().len(), 1);
    assert_eq!(backup["run_configs"][0]["id"], cfg.id);
    assert_eq!(backup["run_commands"].as_array().unwrap().len(), 2);
    assert_eq!(backup["run_commands"][0]["command"], "echo first");
    assert!(backup["created_at"].as_str().unwrap().ends_with('Z'));
    // Applying again does not migrate (and back up) again.
    db.with(|q| apply(q.conn(), q.data_dir())).unwrap();
    assert_eq!(
        std::fs::read_dir(dir.path().join("backups"))
            .unwrap()
            .count(),
        1,
        "migration ran again"
    );
}

#[test]
fn named_runs_backup_failure_aborts() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open_in(dir.path()).unwrap();
    let app_dir = tempfile::tempdir().unwrap();
    db.with(|q| {
        let ws = q.create_workspace_t("workspace", None, None)?;
        let app = q.create_app_t(ws.id, "app", &app_dir.path().to_string_lossy())?;
        let set = q.resolve_active(app.id)?;
        let cfg = q.upsert_run_config(
            set.id,
            "dev",
            Some("sequential"),
            Some(&[
                t::RunCommandInput { label: None, command: "echo first".into() },
                t::RunCommandInput { label: None, command: "echo second".into() },
            ]),
        )?;
        q.conn().execute_batch(
            "ALTER TABLE run_configs DROP COLUMN name; ALTER TABLE run_configs DROP COLUMN detect_ready;",
        )?;
        std::fs::write(dir.path().join("backups"), b"blocked")?;
        assert!(crate::schema::add_named_runs(q.conn()).is_err(), "expected backup failure");
        assert!(!has_column(q.conn(), "run_configs", "name")?, "schema changed without backup");
        let command: String = q.conn().query_row(
            "SELECT command FROM run_commands WHERE id = ?",
            [cfg.commands[0].id],
            |r| r.get(0),
        )?;
        assert_eq!(command, "echo first");
        Ok(())
    })
    .unwrap();
}

#[test]
fn named_runs_empty_apps_rename_copy_and_rollback() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open_in(dir.path()).unwrap();
    let app_dir = tempfile::tempdir().unwrap();
    db.with(|q| {
        let ws = q.create_workspace_t("ws", None, None)?;
        let app = q.create_app_t(ws.id, "app", &app_dir.path().to_string_lossy())?;
        let set = q.resolve_active(app.id)?;
        assert!(
            q.list_run_configs(set.id)?.is_empty(),
            "new app has configurations"
        );
        let cmd = |c: &str| {
            Some(vec![t::RunCommandInput {
                label: None,
                command: c.into(),
            }])
        };
        let first = q.save_named_run(
            set.id,
            "custom-one",
            &RunSaveInput {
                name: Some("My server".into()),
                detect_ready: Some(true),
                commands: cmd("echo hello"),
                ..Default::default()
            },
        )?;
        let renamed = q.save_named_run(
            set.id,
            &first.kind,
            &RunSaveInput {
                name: Some("Renamed server".into()),
                ..Default::default()
            },
        )?;
        assert!(
            renamed.id == first.id
                && renamed.commands[0].id == first.commands[0].id
                && renamed.detect_ready,
            "rename lost identity: {renamed:?}"
        );
        let second = q.save_named_run(
            set.id,
            "custom-two",
            &RunSaveInput {
                name: Some("Tests".into()),
                commands: cmd("echo tests"),
                ..Default::default()
            },
        )?;
        let dup = q.save_named_run(
            set.id,
            &second.kind,
            &RunSaveInput {
                name: Some("Renamed server".into()),
                commands: cmd("should roll back"),
                ..Default::default()
            },
        );
        assert!(dup.is_err(), "duplicate name accepted");
        let after = q
            .get_run_config_by_config_set_t(set.id, &second.kind)?
            .unwrap();
        assert!(
            after.name == "Tests" && after.commands[0].id == second.commands[0].id,
            "failed save changed data: {after:?}"
        );
        let target = q.create_config_set_t(app.id, "copy")?;
        q.copy_from(
            set.id,
            target.id,
            Some(&t::CopyParts {
                env: Some(json!(false)),
                templates: Some(json!(false)),
                run_configs: Some(json!([first.kind])),
                ..Default::default()
            }),
        )?;
        let copied = q.list_run_configs_t(target.id)?;
        assert!(
            copied.len() == 1
                && copied[0].name == "Renamed server"
                && copied[0].detect_ready
                && copied[0].commands[0].command == "echo hello",
            "copy lost data: {copied:?}"
        );
        Ok(())
    })
    .unwrap();
}

// ---- extra coverage of the port's own helpers -------------------------------

#[test]
fn transactions_commit_and_roll_back() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open_in(dir.path()).unwrap();
    db.tx(|q| q.create_workspace_t("kept", None, None).map(|_| ()))
        .unwrap();
    let failed: crate::Result<()> = db.tx(|q| {
        q.create_workspace_t("dropped", None, None)?;
        Err(crate::Error::msg("boom"))
    });
    assert!(failed.is_err());
    // atomic nests inside tx and rolls back alone.
    db.tx(|q| {
        let r: crate::Result<()> = q.atomic(|q| {
            q.create_workspace_t("inner", None, None)?;
            Err(crate::Error::msg("inner fails"))
        });
        assert!(r.is_err());
        q.create_workspace_t("outer", None, None)?;
        Ok(())
    })
    .unwrap();
    let names: Vec<String> = db
        .with(|q| q.list_workspaces_t())
        .unwrap()
        .into_iter()
        .map(|w| w.name)
        .collect();
    assert_eq!(names, ["kept", "outer"]);
}

#[test]
fn opens_in_wal_mode_and_checkpoints_when_quiet() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open_in(dir.path()).unwrap();
    let wal = dir.path().join(format!("{}-wal", crate::DB_FILE));
    let wal_len = || std::fs::metadata(&wal).map(|m| m.len()).unwrap_or(0);
    let (mode, sync): (String, i64) = db
        .with_conn(|c| {
            Ok((
                c.query_row("PRAGMA journal_mode", [], |r| r.get(0))?,
                c.query_row("PRAGMA synchronous", [], |r| r.get(0))?,
            ))
        })
        .unwrap();
    assert_eq!(mode, "wal");
    assert_eq!(sync, 1, "synchronous=NORMAL");

    // Nothing written: no checkpoint.
    assert!(!db.checkpoint_tick().unwrap());
    db.with(|q| q.create_workspace_t("w", None, None).map(|_| ()))
        .unwrap();
    assert!(wal_len() > 0, "the commit went to the log");
    // First tick sees new writes: still busy, waits.
    assert!(!db.checkpoint_tick().unwrap());
    // Next tick, nothing new: quiet, checkpoint and truncate the log.
    assert!(db.checkpoint_tick().unwrap());
    assert_eq!(wal_len(), 0, "the log was folded into the main file");
    assert!(!db.checkpoint_tick().unwrap());

    // The main file alone holds the data.
    db.with(|q| q.create_workspace_t("x", None, None).map(|_| ()))
        .unwrap();
    db.close().unwrap();
    assert!(!wal.exists() || wal_len() == 0);
    let copy = tempfile::tempdir().unwrap();
    std::fs::copy(
        dir.path().join(crate::DB_FILE),
        copy.path().join(crate::DB_FILE),
    )
    .unwrap();
    let reopened = Db::open_in(copy.path()).unwrap();
    let names: Vec<String> = reopened
        .with(|q| q.list_workspaces_t())
        .unwrap()
        .into_iter()
        .map(|w| w.name)
        .collect();
    assert_eq!(names, ["w", "x"]);
}

#[test]
fn open_seeds_ready_url_patterns_once() {
    let dir = tempfile::tempdir().unwrap();
    let n = {
        let db = Db::open_in(dir.path()).unwrap();
        db.with(|q| q.list_ready_url_patterns_t()).unwrap().len()
    };
    assert_eq!(n, crate::seed::DEFAULT_READY_URL_PATTERNS.len());
    let db = Db::open_in(dir.path()).unwrap();
    let rows = db.with(|q| q.list_ready_url_patterns_t()).unwrap();
    assert_eq!(rows.len(), n);
    assert_eq!(rows[0].key.as_deref(), Some("next-local"));
    let user = db
        .with(|q| q.create_ready_url_pattern_user("mine", "x", "i"))
        .unwrap();
    assert_eq!((user.key, user.sort_order), (None, n as i64));
}

#[test]
fn env_store_rules() {
    let opts = vec![
        t::EnvVarOption {
            label: "a".into(),
            value: "1".into(),
        },
        t::EnvVarOption {
            label: "b".into(),
            value: "<2>".into(),
        },
    ];
    assert_eq!(
        crate::env_store("x", &[], "").unwrap(),
        ("x".into(), "[]".into(), String::new())
    );
    let (v, json, sel) = crate::env_store("ignored", &opts, "b").unwrap();
    assert_eq!((v.as_str(), sel.as_str()), ("<2>", "b"));
    // Go's HTML-safe escaping keeps stored text identical.
    let expected = r#"[{"label":"a","value":"1"},{"label":"b","value":"BS2"}]"#
        .replace("BS2", &format!("{0}u003c2{0}u003e", '\\'));
    assert_eq!(json, expected);
    assert_eq!(crate::decode_env_options(&json)[1].value, "<2>");
    let (_, _, sel) = crate::env_store("", &opts, "gone").unwrap();
    assert_eq!(sel, "a");
    let var = t::EnvVar {
        options: opts.clone(),
        selected: "b".into(),
        ..Default::default()
    };
    let (v, json, _) = crate::env_store_value(&var, "new").unwrap();
    assert_eq!(v, "new");
    assert!(json.contains(r#""value":"new""#));
    assert!(
        crate::normalize_env_options(&[t::EnvVarOption {
            label: " ".into(),
            value: "".into()
        }])
        .is_err()
    );
    assert!(
        crate::normalize_env_options(&opts.iter().cloned().chain(opts.clone()).collect::<Vec<_>>())
            .is_err()
    );
    assert_eq!(crate::normalize_flags("").unwrap(), "i");
    assert!(crate::normalize_flags("q").is_err());
}

#[test]
fn blueprints_and_env_provider_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open_in(dir.path()).unwrap();
    db.with(|q| {
        let bp = q.create_blueprint_t(t::BlueprintInput {
            name: "  Vite ".into(),
            create_folder: true,
            commands: vec![
                t::BlueprintCommand {
                    label: Some(" ".into()),
                    command: " bun i ".into(),
                },
                t::BlueprintCommand {
                    label: None,
                    command: "  ".into(),
                },
            ],
            ..Default::default()
        })?;
        assert_eq!(bp.name, "Vite");
        assert_eq!(
            bp.commands,
            [t::BlueprintCommand {
                label: None,
                command: "bun i".into()
            }]
        );
        let dup = q.create_blueprint_t(t::BlueprintInput {
            name: "Vite".into(),
            ..Default::default()
        });
        assert_eq!(
            dup.unwrap_err().to_string(),
            "A blueprint with this name already exists"
        );
        assert_eq!(
            q.get_blueprint_t(999).unwrap_err().to_string(),
            "Blueprint not found"
        );

        let ws = q.create_workspace_t("w", None, None)?;
        let app = q.create_app_t(ws.id, "a", ".")?;
        let set = q.resolve_active(app.id)?;
        assert_eq!(q.env_provider(false, set.id)?.timeout, 30);
        q.save_env_provider(
            false,
            set.id,
            &t::EnvProvider {
                command: "x".into(),
                directory: "".into(),
                timeout: 5,
            },
        )?;
        assert_eq!(q.env_provider(false, set.id)?.timeout, 5);
        // A stored object without a timeout keeps the default, as in Go.
        q.save_app_env_provider(set.id, r#"{"command":"y"}"#)?;
        let p = q.env_provider(false, set.id)?;
        assert_eq!((p.command.as_str(), p.timeout), ("y", 30));
        Ok(())
    })
    .unwrap();
}

#[test]
fn copy_parts_selectors() {
    assert!(crate::has_any_part(None));
    assert!(crate::has_any_part(Some(&t::CopyParts::default())));
    let off = t::CopyParts {
        env: Some(json!(false)),
        templates: Some(json!(false)),
        dev: Some(json!(false)),
        prod: Some(json!([])),
        build: Some(json!(false)),
        setup: Some(json!(false)),
        run_configs: Some(json!(false)),
    };
    assert!(!crate::has_any_part(Some(&off)));
    assert!(crate::has_any_part(Some(&t::CopyParts {
        run_configs: Some(json!(["x"])),
        ..off
    })));
}
