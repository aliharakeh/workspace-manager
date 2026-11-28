//! Opens a database written by the **Go** daemon (recorded once, kept as
//! `fixtures/go-current.db`) and compares what wm-db reads with what the
//! Go daemon answered over RPC when the fixture was made
//! (`fixtures/go-current.expected.json`).

use serde_json::{Map, Value, json};
use std::path::Path;
use wm_db::Db;

fn open_fixture() -> (Db, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/go-current.db");
    std::fs::copy(fixture, dir.path().join(wm_db::DB_FILE)).unwrap();
    (Db::open_in(dir.path()).unwrap(), dir)
}

fn file_name(path: &str) -> String {
    path.rsplit(['/', char::from(92)])
        .next()
        .unwrap_or("")
        .to_string()
}

fn expected() -> Value {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/go-current.expected.json");
    serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
}

#[test]
fn reads_what_the_go_daemon_wrote() {
    let (db, dir) = open_fixture();
    let want = expected();
    let mut got = Map::new();
    db.with(|q| {
        let mut workspaces = q.list_workspaces_t()?;
        for w in &mut workspaces {
            if !w.logo_path.is_empty() {
                // The logos folder of the temp data folder.
                assert_eq!(
                    Path::new(&w.logo_path).parent().unwrap(),
                    dir.path().join("logos")
                );
            }
            w.logo_path = file_name(&w.logo_path);
        }
        let mut apps = Map::new();
        let mut details = Map::new();
        let mut links = Map::new();
        for w in &workspaces {
            let mut list = q.list_apps_by_workspace_t(w.id)?;
            for a in &mut list {
                a.project_path = file_name(&a.project_path);
                for s in q.list_config_sets_by_app_t(a.id)? {
                    let d = q.config_set_detail_t(&s)?;
                    details.insert(s.id.to_string(), serde_json::to_value(d).unwrap());
                }
                links.insert(a.id.to_string(), json!(q.list_worktree_links_t(a.id)?));
            }
            apps.insert(w.id.to_string(), serde_json::to_value(list).unwrap());
        }
        got.insert(
            "workspaces".into(),
            serde_json::to_value(workspaces).unwrap(),
        );
        got.insert("apps".into(), Value::Object(apps));
        got.insert("config_set_details".into(), Value::Object(details));
        got.insert("worktree_links".into(), Value::Object(links));
        got.insert(
            "blueprints".into(),
            serde_json::to_value(q.list_blueprints_t()?).unwrap(),
        );
        got.insert(
            "ready_url_patterns".into(),
            serde_json::to_value(q.list_ready_url_patterns_t()?).unwrap(),
        );
        got.insert(
            "settings".into(),
            serde_json::to_value(q.settings_map()?).unwrap(),
        );
        Ok(())
    })
    .unwrap();
    let got = Value::Object(got);
    for key in want.as_object().unwrap().keys() {
        assert_eq!(
            got[key], want[key],
            "section {key} differs from the Go daemon's answer"
        );
    }
}

#[test]
fn go_data_has_the_expected_shape() {
    let (db, dir) = open_fixture();
    db.with(|q| {
        // Option variable: value mirrors the selected option.
        let mode = q.get_env_var_by_key(1, "MODE")?.expect("MODE");
        assert_eq!(
            (mode.value.as_str(), mode.selected.as_str()),
            ("production", "prod")
        );
        assert_eq!(
            wm_db::decode_env_options(&mode.options)
                .iter()
                .map(|o| o.label.as_str())
                .collect::<Vec<_>>(),
            ["dev", "prod"]
        );
        // The private flag and a value Go stored HTML-escaped inside JSON-free columns.
        let secret = q.get_env_var_by_key(1, "SECRET")?.expect("SECRET");
        assert_eq!((secret.private, secret.value.as_str()), (1, "s3cr<t>"));
        // Linked shared variable and its provenance.
        let shared = q.get_env_var_by_key(3, "API_URL")?.expect("API_URL");
        assert_eq!(shared.shared_var_id, Some(1));
        assert_eq!(q.list_apps_linked_to_shared_set(1)?, [1]);
        assert_eq!(q.list_linked_shared_set_ids()?, [1]);
        let usage = q.list_shared_usage_by_set(1)?;
        assert_eq!((usage.len(), usage[0].app_name.as_str()), (1, "web"));
        // Run configs, including a custom key.
        let configs = q.list_run_configs_t(1)?;
        let kinds: Vec<_> = configs
            .iter()
            .map(|c| (c.kind.as_str(), c.name.as_str()))
            .collect();
        assert_eq!(kinds, [("dev", "Dev"), ("custom-checks", "Checks")]);
        assert_eq!(configs[0].mode, "sequential");
        assert!(configs[0].detect_ready && !configs[1].detect_ready);
        // Env provider saved by Go.
        let p = q.env_provider(false, 3)?;
        assert_eq!(
            (p.command.as_str(), p.directory.as_str(), p.timeout),
            ("node env.js", ".", 12)
        );
        assert_eq!(q.env_provider(false, 1)?.timeout, 30);
        // Notes and the user ready-URL pattern.
        let notes = q.list_notes(1)?;
        assert_eq!((notes.len(), notes[0].title.as_str()), (1, "Todo"));
        let patterns = q.list_ready_url_patterns_t()?;
        assert_eq!(patterns.last().unwrap().key, None);
        // The workspace logo is a managed file name.
        let name = q.workspace_logo_name(1)?.expect("logo name");
        assert!(wm_db::logos::is_logo_name(&name));
        Ok(())
    })
    .unwrap();
    // Opening must not have run any data migration on a current database.
    assert!(!dir.path().join("backups").exists());
}

#[test]
fn writes_into_a_go_database_and_keeps_it_consistent() {
    let (db, _dir) = open_fixture();
    db.tx(|q| {
        let app = q.create_app_t(2, "extra", "extra")?;
        assert_eq!(app.id, 3, "AUTOINCREMENT continues where Go stopped");
        assert_eq!(app.name, "extra");
        let apps = q.list_apps_by_workspace_t(2)?;
        assert_eq!(apps.len(), 1);
        // Deleting a workspace cascades (foreign keys are on).
        assert_eq!(q.delete_workspace(1)?, 1);
        assert!(q.list_config_sets_by_app(1)?.is_empty());
        assert!(q.get_env_var_by_key(1, "PORT")?.is_none());
        Ok(())
    })
    .unwrap();
}
