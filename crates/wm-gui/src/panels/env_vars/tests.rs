//! The panel against a scripted daemon (`Link::fake`): what it loads, what it
//! sends, and that unsaved edits survive a reload.

use std::sync::{Arc, Mutex};

use gpui::{TestAppContext, WindowHandle};
use serde_json::{Value, json};
use wm_api::types::App as AppRow;

use super::*;
use crate::link::Link;
use crate::local::LocalStore;
use crate::state::Stores;

#[derive(Default)]
struct Daemon {
    vars: Vec<Value>,
    calls: Vec<(String, Value)>,
}

fn var(id: i64, key: &str, value: &str) -> Value {
    json!({"id": id, "config_set_id": 100, "key": key, "value": value,
           "private": false, "options": [], "selected": "", "shared_var_id": null})
}

fn shared_var(id: i64, key: &str, value: &str) -> Value {
    let mut v = var(id, key, value);
    v["shared_var_id"] = json!(9);
    v
}

fn choice_var(id: i64, key: &str) -> Value {
    let mut v = var(id, key, "1");
    v["options"] = json!([{"label": "a", "value": "1"}, {"label": "b", "value": "2"}]);
    v["selected"] = json!("a");
    v
}

struct Fixture {
    stores: Stores,
    daemon: Arc<Mutex<Daemon>>,
    _dir: tempfile::TempDir,
}

impl Fixture {
    fn calls(&self, method: &str) -> Vec<Value> {
        self.daemon
            .lock()
            .unwrap()
            .calls
            .iter()
            .filter(|(m, _)| m == method)
            .map(|(_, p)| p.clone())
            .collect()
    }
}

fn fixture(cx: &mut TestAppContext, vars: Vec<Value>) -> Fixture {
    let daemon = Arc::new(Mutex::new(Daemon {
        vars,
        ..Default::default()
    }));
    let d = daemon.clone();
    let link = Link::fake(move |method, params| {
        let mut d = d.lock().unwrap();
        d.calls.push((method.to_string(), params.clone()));
        Ok(match method {
            "envVars.list" => Value::Array(d.vars.clone()),
            "configSets.list" => json!([
                {"id": 100, "app_id": 10, "name": "Default",
                 "shared_set_id": 9, "shared_set_name": "Prod"}
            ]),
            "envProvider.get" => json!({"command": "", "directory": "", "timeout": 30}),
            "envVars.create" => {
                let b = &params["body"];
                let mut v = var(50, b["key"].as_str().unwrap(), b["value"].as_str().unwrap());
                v["private"] = b["private"].clone();
                d.vars.push(v.clone());
                v
            }
            "envVars.update" => {
                let id = params["id"].as_i64().unwrap();
                let b = params["body"].clone();
                let slot = d.vars.iter_mut().find(|v| v["id"] == id).unwrap();
                for k in ["key", "value", "private", "selected"] {
                    if !b[k].is_null() {
                        slot[k] = b[k].clone();
                    }
                }
                slot.clone()
            }
            _ => json!({"ok": true}),
        })
    });
    let dir = tempfile::tempdir().unwrap();
    let local = LocalStore::load(dir.path());
    let stores = cx.update(|cx| {
        gpui_component::init(cx);
        let stores = Stores::new(link, local, cx);
        let app = AppRow {
            id: 10,
            workspace_id: 1,
            name: "web".into(),
            active_config_set_id: Some(100),
            ..Default::default()
        };
        stores
            .apps
            .update(cx, |a, cx| a.set_workspace(1, vec![app], cx));
        stores
    });
    Fixture {
        stores,
        daemon,
        _dir: dir,
    }
}

fn open(f: &Fixture, cx: &mut TestAppContext) -> WindowHandle<EnvVarsPanel> {
    let ctx = PanelCtx {
        stores: f.stores.clone(),
        workspace_id: Some(1),
        app_id: Some(10),
    };
    let window = cx.add_window(|window, cx| EnvVarsPanel::new(ctx, window, cx));
    cx.run_until_parked();
    window
}

#[gpui::test]
async fn loads_own_and_shared_rows_apart(cx: &mut TestAppContext) {
    let f = fixture(
        cx,
        vec![
            var(1, "A", "1"),
            shared_var(2, "S", "x"),
            choice_var(3, "C"),
        ],
    );
    let window = open(&f, cx);
    window
        .update(cx, |p, _, _| {
            assert!(!p.loading);
            assert_eq!(p.rows.len(), 2, "own rows are editable");
            assert_eq!(
                p.shared_rows.len(),
                1,
                "shared rows are separate and read-only"
            );
            assert!(p.shared_rows.contains_key(&2));
            assert!(!p.rows.contains_key(&2));
            assert!(p.config_set.as_ref().unwrap().shared_set_id.is_some());
        })
        .unwrap();
}

#[gpui::test]
async fn unsaved_edits_survive_a_silent_reload(cx: &mut TestAppContext) {
    let f = fixture(cx, vec![var(1, "A", "1"), var(2, "B", "2")]);
    let window = open(&f, cx);
    window
        .update(cx, |p, window, cx| {
            let row = p.rows[&1].clone();
            let (key, value) = row.read_with(cx, |r, _| (r.key.clone(), r.value.clone()));
            secret::set_text(&key, "A_RENAMED", window, cx);
            secret::set_text(&value, "typed", window, cx);
        })
        .unwrap();
    // Another client writes row 2: the list is refetched in place.
    f.daemon.lock().unwrap().vars[1]["value"] = json!("changed elsewhere");
    f.stores
        .apps
        .update(cx, |a, cx| a.signal_app_data("envVar", cx));
    cx.run_until_parked();
    assert_eq!(f.calls("envVars.list").len(), 2);
    window
        .update(cx, |p, _, cx| {
            let row = p.rows[&1].clone();
            let (key, value) = row.read_with(cx, |r, _| (r.key.clone(), r.value.clone()));
            assert_eq!(input_value(&key, cx), "A_RENAMED");
            assert_eq!(input_value(&value, cx), "typed");
            // The row whose daemon value changed takes it.
            let other = p.rows[&2].clone();
            let v = other.read_with(cx, |r, _| r.value.clone());
            assert_eq!(input_value(&v, cx), "changed elsewhere");
        })
        .unwrap();
}

#[gpui::test]
async fn row_save_sends_key_and_value_for_a_plain_variable(cx: &mut TestAppContext) {
    let f = fixture(cx, vec![var(1, "A", "1")]);
    let window = open(&f, cx);
    window
        .update(cx, |p, window, cx| {
            let row = p.rows[&1].clone();
            row.update(cx, |r, cx| {
                secret::set_text(&r.key, " NEW ", window, cx);
                secret::set_text(&r.value, "v2", window, cx);
                r.save(window, cx);
            });
        })
        .unwrap();
    cx.run_until_parked();
    let calls = f.calls("envVars.update");
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0]["id"], 1);
    assert_eq!(calls[0]["body"]["key"], "NEW");
    assert_eq!(calls[0]["body"]["value"], "v2");
    window
        .update(cx, |p, _, _| assert_eq!(p.vars[0].key, "NEW"))
        .unwrap();
}

#[gpui::test]
async fn row_save_of_a_choice_sends_only_the_key(cx: &mut TestAppContext) {
    let f = fixture(cx, vec![choice_var(3, "C")]);
    let window = open(&f, cx);
    window
        .update(cx, |p, window, cx| {
            p.rows[&3].update(cx, |r, cx| {
                secret::set_text(&r.key, "C2", window, cx);
                r.save(window, cx);
            });
        })
        .unwrap();
    cx.run_until_parked();
    let calls = f.calls("envVars.update");
    assert_eq!(calls[0]["body"]["key"], "C2");
    assert!(calls[0]["body"]["value"].is_null());
}

#[gpui::test]
async fn an_empty_key_is_refused_without_a_call(cx: &mut TestAppContext) {
    let f = fixture(cx, vec![var(1, "A", "1")]);
    let window = open(&f, cx);
    window
        .update(cx, |p, window, cx| {
            // The add form is empty.
            p.add(window, cx);
            p.rows[&1].update(cx, |r, cx| {
                secret::set_text(&r.key, "  ", window, cx);
                r.save(window, cx);
            });
        })
        .unwrap();
    cx.run_until_parked();
    assert!(f.calls("envVars.create").is_empty());
    assert!(f.calls("envVars.update").is_empty());
}

#[gpui::test]
async fn adding_sends_the_private_flag_and_clears_the_form(cx: &mut TestAppContext) {
    let f = fixture(cx, vec![var(1, "B", "1")]);
    let window = open(&f, cx);
    window
        .update(cx, |p, window, cx| {
            secret::set_text(&p.key, "  A_KEY ", window, cx);
            secret::set_text(&p.value, "secret", window, cx);
            p.set_private(true, window, cx);
            p.add(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    let calls = f.calls("envVars.create");
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0]["appID"], 10);
    assert_eq!(calls[0]["body"]["key"], "A_KEY");
    assert_eq!(calls[0]["body"]["value"], "secret");
    assert_eq!(calls[0]["body"]["private"], true);
    window
        .update(cx, |p, _, cx| {
            assert_eq!(input_value(&p.key, cx), "");
            assert!(!p.is_private);
            // Sorted by key, so the new one comes first.
            assert_eq!(p.vars[0].key, "A_KEY");
            assert!(p.rows.contains_key(&50));
        })
        .unwrap();
}

#[gpui::test]
async fn delete_removes_the_row(cx: &mut TestAppContext) {
    let f = fixture(cx, vec![var(1, "A", "1"), var(2, "B", "2")]);
    let window = open(&f, cx);
    window.update(cx, |p, _, cx| p.delete(1, cx)).unwrap();
    cx.run_until_parked();
    assert_eq!(f.calls("envVars.delete")[0]["id"], 1);
    window
        .update(cx, |p, _, _| {
            assert_eq!(p.vars.len(), 1);
            assert!(!p.rows.contains_key(&1));
        })
        .unwrap();
}
