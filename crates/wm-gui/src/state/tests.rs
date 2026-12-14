//! Tests of the event pump and the reload rules, on GPUI's `TestAppContext`
//! with a scripted daemon (`Link::fake`): nothing here touches a socket.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use gpui::TestAppContext;
use serde_json::{Value, json};
use wm_api::DataChanged;
use wm_api::types::{LogEvent, ProcessState, StatusEvent};

use super::*;
use crate::link::{Link, LinkEvent, UiEvent};
use crate::local::LocalStore;
use crate::route::{AppTab, Route};

// ------------------------------------------------------------ fake daemon

#[derive(Default)]
struct Daemon {
    workspaces: Vec<Value>,
    apps: HashMap<i64, Vec<Value>>,
    status: HashMap<i64, Value>,
    /// Methods that fail.
    fail: HashSet<&'static str>,
    calls: Vec<(String, Value)>,
}

impl Daemon {
    fn count(&self, method: &str) -> usize {
        self.calls.iter().filter(|(m, _)| m == method).count()
    }
}

type Shared = Arc<Mutex<Daemon>>;

fn ws(id: i64, name: &str, pinned: bool) -> Value {
    json!({"id": id, "name": name, "pinned": pinned, "logo_path": ""})
}

fn app(id: i64, workspace: i64, name: &str, set: i64) -> Value {
    json!({"id": id, "workspace_id": workspace, "name": name, "active_config_set_id": set})
}

fn daemon() -> Shared {
    let d = Daemon {
        workspaces: vec![
            ws(1, "Alpha", false),
            ws(2, "Beta", true),
            ws(3, "Gamma", false),
        ],
        apps: HashMap::from([
            (1, vec![app(10, 1, "web", 100), app(11, 1, "api", 101)]),
            (2, vec![app(20, 2, "docs", 200)]),
            (3, vec![]),
        ]),
        ..Default::default()
    };
    Arc::new(Mutex::new(d))
}

fn link(d: &Shared) -> Link {
    let d = d.clone();
    Link::fake(move |method, params| {
        let mut d = d.lock().unwrap();
        d.calls.push((method.to_string(), params.clone()));
        if d.fail.contains(method) {
            anyhow::bail!("boom: {method}");
        }
        Ok(match method {
            "workspaces.list" => Value::Array(d.workspaces.clone()),
            "apps.list" => {
                let id = params["workspaceID"].as_i64().unwrap_or(0);
                Value::Array(d.apps.get(&id).cloned().unwrap_or_default())
            }
            "runner.workspaceStatus" => {
                let id = params["workspaceID"].as_i64().unwrap_or(0);
                let ids: Vec<i64> = d
                    .apps
                    .get(&id)
                    .map(|v| v.iter().filter_map(|a| a["id"].as_i64()).collect())
                    .unwrap_or_default();
                Value::Array(
                    ids.iter()
                        .filter_map(|i| d.status.get(i).cloned())
                        .collect(),
                )
            }
            "runner.status" => {
                let id = params["appID"].as_i64().unwrap_or(0);
                d.status.get(&id).cloned().unwrap_or(json!({"appId": id}))
            }
            "runner.output" => json!({"data": "", "end": 0}),
            "runConfig.list" => json!([
                {"id": 1, "kind": "dev", "name": "Dev", "commands": [{"command": "echo hi"}]},
                {"id": 2, "kind": "build", "name": "Build", "commands": []}
            ]),
            "settings.get" => json!({"shortcut.search": "ctrl+k"}),
            "settings.set" => json!({}),
            _ => json!({"ok": true}),
        })
    })
}

struct Fixture {
    stores: Stores,
    daemon: Shared,
    _dir: tempfile::TempDir,
}

fn fixture(cx: &mut TestAppContext) -> Fixture {
    let d = daemon();
    let dir = tempfile::tempdir().unwrap();
    let local = LocalStore::load(dir.path());
    let link = link(&d);
    let stores = cx.update(|cx| {
        gpui_component::init(cx);
        Stores::new(link, local, cx)
    });
    Fixture {
        stores,
        daemon: d,
        _dir: dir,
    }
}

impl Fixture {
    fn boot(&self, cx: &mut TestAppContext) {
        cx.update(|cx| self.stores.bootstrap(cx));
        cx.run_until_parked();
    }

    fn dispatch(&self, cx: &mut TestAppContext, events: Vec<LinkEvent>) {
        cx.update(|cx| self.stores.dispatch(events, cx));
        cx.run_until_parked();
    }

    fn data_changed(&self, cx: &mut TestAppContext, entity: &str, ids: &[i64]) {
        self.dispatch(
            cx,
            vec![LinkEvent::Daemon(UiEvent::DataChanged(DataChanged {
                entity: entity.into(),
                ids: ids.to_vec(),
            }))],
        );
    }

    fn lists_loaded(&self) -> usize {
        self.daemon.lock().unwrap().count("workspaces.list")
    }

    fn open_app(&self, cx: &mut TestAppContext, ws: i64, app: i64) {
        cx.update(|cx| self.stores.go_app(ws, app, AppTab::Env, cx));
        cx.run_until_parked();
    }

    /// Records every `AppStoreEvent`.
    fn watch_apps(&self, cx: &mut TestAppContext) -> Arc<Mutex<Vec<AppStoreEvent>>> {
        let log = Arc::new(Mutex::new(Vec::new()));
        let l = log.clone();
        cx.update(|cx| {
            cx.subscribe(&self.stores.apps, move |_, ev: &AppStoreEvent, _| {
                l.lock().unwrap().push(ev.clone())
            })
            .detach();
        });
        log
    }
}

// -------------------------------------------------------------- pure rules

#[test]
fn reload_rules_of_app_tsx() {
    use DataPlan::*;
    let ev = |entity: &str, ids: &[i64]| DataChanged {
        entity: entity.into(),
        ids: ids.to_vec(),
    };
    // workspace and app reload the lists, whatever is open.
    assert_eq!(plan_data_changed(&ev("workspace", &[]), None), ReloadLists);
    assert_eq!(plan_data_changed(&ev("app", &[9]), Some(5)), ReloadLists);
    // a shared set write is its own signal.
    assert_eq!(
        plan_data_changed(&ev("sharedSet", &[1]), None),
        SharedChanged
    );
    // nothing open: app data is ignored.
    assert_eq!(plan_data_changed(&ev("envVar", &[5]), None), Ignore);
    // not an app data entity.
    assert_eq!(plan_data_changed(&ev("settings", &[]), Some(5)), Ignore);
    assert_eq!(plan_data_changed(&ev("blueprint", &[5]), Some(5)), Ignore);
    // the open app is (or is not) among the ids.
    assert_eq!(plan_data_changed(&ev("envVar", &[5, 6]), Some(5)), AppData);
    assert_eq!(plan_data_changed(&ev("envVar", &[6]), Some(5)), Ignore);
    // no ids: the write spans rows, refresh the open app.
    assert_eq!(plan_data_changed(&ev("template", &[]), Some(5)), AppData);
    for entity in APP_DATA_ENTITIES {
        if entity != "app" {
            assert_eq!(
                plan_data_changed(&ev(entity, &[5]), Some(5)),
                AppData,
                "{entity}"
            );
        }
    }
}

// ----------------------------------------------------------------- bootstrap

#[gpui::test]
async fn bootstrap_loads_lists_and_selects_the_first_workspace(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.boot(cx);
    cx.update(|cx| {
        let w = f.stores.workspaces.read(cx);
        assert!(!w.loading);
        assert!(w.server_error.is_none());
        // The daemon's order is kept; display puts the pinned one first.
        assert_eq!(w.ids(), [1, 2, 3]);
        assert_eq!(
            w.ordered().iter().map(|w| w.id).collect::<Vec<_>>(),
            [2, 1, 3]
        );
        assert_eq!(f.stores.apps.read(cx).apps(1).len(), 2);
        // "Normalize the URL": nothing open, so the first workspace opens.
        assert_eq!(f.stores.route(cx), Route::workspace(1));
    });
    // The first load refreshes shared links in the background (it never
    // runs a script).
    let d = f.daemon.lock().unwrap();
    assert_eq!(d.count("sharedLinks.refresh"), 1);
    assert_eq!(d.count("workspaces.list"), 1);
}

#[gpui::test]
async fn the_first_connection_does_not_load_twice(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.boot(cx);
    f.dispatch(cx, vec![LinkEvent::Connected]);
    assert_eq!(f.lists_loaded(), 1);
    cx.update(|cx| assert!(f.stores.workspaces.read(cx).connected));
}

#[gpui::test]
async fn list_reloads_coalesce(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.boot(cx);
    let before = f.lists_loaded();
    cx.update(|cx| {
        for _ in 0..5 {
            f.stores.reload_lists(cx);
        }
    });
    cx.run_until_parked();
    // One in flight, then one for everything asked meanwhile.
    assert!(f.lists_loaded() - before <= 2);
    assert!(f.lists_loaded() > before);
}

#[gpui::test]
async fn failed_bootstrap_shows_the_error_state_and_a_toast(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.daemon.lock().unwrap().fail.insert("workspaces.list");
    f.boot(cx);
    cx.update(|cx| {
        let w = f.stores.workspaces.read(cx);
        assert!(!w.loading);
        assert!(w.server_error.as_deref().unwrap().contains("boom"));
        assert_eq!(f.stores.notices.read(cx).errors().len(), 1);
    });
    // Retry succeeds and clears the error.
    f.daemon.lock().unwrap().fail.clear();
    cx.update(|cx| f.stores.retry(cx));
    cx.run_until_parked();
    cx.update(|cx| {
        let w = f.stores.workspaces.read(cx);
        assert!(w.server_error.is_none() && !w.connecting);
        assert_eq!(w.workspaces.len(), 3);
    });
}

// ---------------------------------------------------------------- the pump

#[gpui::test]
async fn workspace_and_app_writes_reload_the_lists(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.boot(cx);
    let before = f.lists_loaded();
    f.data_changed(cx, "workspace", &[]);
    assert_eq!(f.lists_loaded(), before + 1);
    f.data_changed(cx, "app", &[10]);
    assert_eq!(f.lists_loaded(), before + 2);

    // The daemon moved an app to another workspace and renamed a workspace:
    // only a reload shows it.
    {
        let mut d = f.daemon.lock().unwrap();
        let moved = d.apps.get_mut(&1).unwrap().remove(1);
        d.apps
            .get_mut(&3)
            .unwrap()
            .push(json!({"id": 11, "workspace_id": 3, "name": "api"}));
        let _ = moved;
        d.workspaces[0] = ws(1, "Alpha renamed", false);
    }
    f.data_changed(cx, "app", &[11]);
    cx.update(|cx| {
        assert_eq!(f.stores.apps.read(cx).apps(1).len(), 1);
        assert_eq!(f.stores.apps.read(cx).apps(3).len(), 1);
        assert_eq!(
            f.stores.workspaces.read(cx).get(1).unwrap().name,
            "Alpha renamed"
        );
    });
}

#[gpui::test]
async fn app_data_events_are_filtered_by_the_open_app(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.boot(cx);
    let log = f.watch_apps(cx);
    let lists = f.lists_loaded();

    // Nothing open yet (a workspace page): ignored.
    f.data_changed(cx, "envVar", &[10]);
    assert!(log.lock().unwrap().is_empty());

    f.open_app(cx, 1, 10);
    // Another app's write: ignored.
    f.data_changed(cx, "envVar", &[11]);
    assert!(log.lock().unwrap().is_empty());
    // The open app: panels are told what changed.
    f.data_changed(cx, "envVar", &[10]);
    f.data_changed(cx, "note", &[10, 11]);
    // No ids: the write spans rows.
    f.data_changed(cx, "template", &[]);
    // Not an app data entity.
    f.data_changed(cx, "settings", &[]);
    let seen: Vec<String> = log
        .lock()
        .unwrap()
        .iter()
        .map(|e| match e {
            AppStoreEvent::AppDataChanged { entity } => entity.clone(),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(seen, ["envVar", "note", "template"]);
    cx.update(|cx| assert_eq!(f.stores.apps.read(cx).app_data_epoch, 3));
    // None of those reload the lists.
    assert_eq!(f.lists_loaded(), lists);
}

#[gpui::test]
async fn shared_set_writes_signal_the_shared_config(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.boot(cx);
    let log = f.watch_apps(cx);
    f.data_changed(cx, "sharedSet", &[1]);
    assert_eq!(
        *log.lock().unwrap(),
        [AppStoreEvent::SharedChanged { ids: vec![1] }]
    );
    cx.update(|cx| assert_eq!(f.stores.apps.read(cx).shared_epoch, 1));
}

#[gpui::test]
async fn reconnect_reloads_everything_and_rebuilds_the_open_app(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.boot(cx);
    f.open_app(cx, 1, 10);
    let (lists, statuses) = {
        let d = f.daemon.lock().unwrap();
        (d.count("workspaces.list"), d.count("runner.status"))
    };
    f.daemon
        .lock()
        .unwrap()
        .workspaces
        .push(ws(4, "Added while away", false));
    f.dispatch(cx, vec![LinkEvent::Disconnected]);
    cx.update(|cx| assert!(!f.stores.workspaces.read(cx).connected));
    f.dispatch(cx, vec![LinkEvent::Connected]);
    cx.update(|cx| {
        assert!(f.stores.workspaces.read(cx).connected);
        assert!(f.stores.workspaces.read(cx).get(4).is_some(), "full reload");
    });
    let d = f.daemon.lock().unwrap();
    assert_eq!(d.count("workspaces.list"), lists + 1);
    assert_eq!(
        d.count("runner.status"),
        statuses + 1,
        "the open app's status is fetched again"
    );
}

#[gpui::test]
async fn a_batch_of_events_reloads_once(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.boot(cx);
    let before = f.lists_loaded();
    let ev = |entity: &str| {
        LinkEvent::Daemon(UiEvent::DataChanged(DataChanged {
            entity: entity.into(),
            ids: vec![],
        }))
    };
    f.dispatch(cx, vec![ev("workspace"), ev("app"), ev("workspace")]);
    assert_eq!(f.lists_loaded(), before + 1);
}

#[gpui::test]
async fn open_run_configs_reload_when_their_entities_change(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.boot(cx);
    cx.update(|cx| {
        f.stores
            .runner
            .update(cx, |r, cx| r.ensure_run_configs(10, cx))
    });
    cx.run_until_parked();
    let n = |f: &Fixture| f.daemon.lock().unwrap().count("runConfig.list");
    assert_eq!(n(&f), 1);
    f.data_changed(cx, "runConfig", &[10]);
    assert_eq!(n(&f), 2);
    f.data_changed(cx, "runConfig", &[11]);
    assert_eq!(n(&f), 2, "another app's configurations");
    f.data_changed(cx, "configSet", &[10]);
    assert_eq!(n(&f), 3);
    // The stored choice wins over `dev`; unknown keys fall back to `dev`.
    cx.update(|cx| {
        f.stores
            .runner
            .update(cx, |r, cx| r.select_run_config(10, "build", cx));
        let chosen = f
            .stores
            .runner
            .read(cx)
            .selected_run_config(10, cx)
            .unwrap();
        assert_eq!(chosen.kind, "build");
        f.stores
            .runner
            .update(cx, |r, cx| r.select_run_config(10, "gone", cx));
        let chosen = f
            .stores
            .runner
            .read(cx)
            .selected_run_config(10, cx)
            .unwrap();
        assert_eq!(chosen.kind, "dev");
    });
}

// ----------------------------------------------------------- runner events

fn status(app: i64, session: &str, cmds: &[i64], running: bool) -> StatusEvent {
    StatusEvent {
        app_id: app,
        session_id: session.into(),
        running,
        kind: "dev".into(),
        processes: cmds
            .iter()
            .map(|c| ProcessState {
                command_id: *c,
                label: format!("cmd{c}"),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    }
}

#[gpui::test]
async fn runner_events_update_statuses_and_terminals(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.boot(cx);
    f.open_app(cx, 1, 10);
    f.dispatch(
        cx,
        vec![LinkEvent::Daemon(UiEvent::Status(status(
            10,
            "s1",
            &[7, 8],
            true,
        )))],
    );
    cx.update(|cx| {
        let r = f.stores.runner.read(cx);
        assert!(r.is_running(10));
        assert_eq!(r.shown.get(&10), Some(&7), "the first command is shown");
        assert!(
            r.terminals.contains_key(&(10, 7)),
            "the open app gets its pane"
        );
        assert!(!r.is_running(11));
    });
    // Output of the second command creates its pane.
    use base64::Engine as _;
    let data = base64::engine::general_purpose::STANDARD.encode("hello\r\n");
    f.dispatch(
        cx,
        vec![LinkEvent::Daemon(UiEvent::Log(LogEvent {
            app_id: 10,
            command_id: 8,
            offset: 0,
            data,
            ..Default::default()
        }))],
    );
    cx.update(|cx| assert!(f.stores.runner.read(cx).terminals.contains_key(&(10, 8))));
    // A new session forgets the panes (offsets restart).
    f.dispatch(
        cx,
        vec![LinkEvent::Daemon(UiEvent::Status(status(
            10,
            "s2",
            &[9],
            true,
        )))],
    );
    cx.update(|cx| {
        let r = f.stores.runner.read(cx);
        assert!(!r.terminals.contains_key(&(10, 8)));
        assert!(r.terminals.contains_key(&(10, 9)));
        assert_eq!(r.shown.get(&10), Some(&9));
    });
    // Another app's output does not create panes for an app that is not open.
    f.dispatch(
        cx,
        vec![LinkEvent::Daemon(UiEvent::Status(status(
            11,
            "x",
            &[1],
            true,
        )))],
    );
    cx.update(|cx| assert!(!f.stores.runner.read(cx).terminals.contains_key(&(11, 1))));
}

#[gpui::test]
async fn statuses_poll_result_replaces_the_map(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.boot(cx);
    f.daemon.lock().unwrap().status.insert(
        10,
        serde_json::to_value(status(10, "s", &[1], true)).unwrap(),
    );
    cx.update(|cx| {
        let ids = f.stores.workspaces.read(cx).ids();
        f.stores
            .runner
            .update(cx, |r, cx| r.refresh_statuses(ids, cx));
    });
    cx.run_until_parked();
    cx.update(|cx| {
        assert!(f.stores.runner.read(cx).is_running(10));
        assert!(!f.stores.runner.read(cx).is_running(20));
    });
    // The app stopped meanwhile: the next poll says so.
    f.daemon.lock().unwrap().status.clear();
    cx.update(|cx| {
        let ids = f.stores.workspaces.read(cx).ids();
        f.stores
            .runner
            .update(cx, |r, cx| r.refresh_statuses(ids, cx));
    });
    cx.run_until_parked();
    cx.update(|cx| assert!(!f.stores.runner.read(cx).is_running(10)));
}

#[gpui::test]
async fn start_and_stop_go_through_the_selected_configuration(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.boot(cx);
    cx.update(|cx| {
        f.stores
            .runner
            .update(cx, |r, cx| r.ensure_run_configs(10, cx))
    });
    cx.run_until_parked();
    cx.update(|cx| {
        f.stores
            .runner
            .update(cx, |r, cx| r.run_action(10, RunAction::Start, cx).detach())
    });
    cx.run_until_parked();
    let d = f.daemon.lock().unwrap();
    let start = d.calls.iter().find(|(m, _)| m == "runner.start").unwrap();
    assert_eq!(
        start.1,
        json!({"appID": 10, "kind": "dev", "configSetID": 0})
    );
}

#[gpui::test]
async fn a_failed_action_is_a_toast_and_clears_busy(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.boot(cx);
    f.daemon.lock().unwrap().fail.insert("runner.stop");
    cx.update(|cx| {
        f.stores
            .runner
            .update(cx, |r, cx| r.run_action(10, RunAction::Stop, cx).detach())
    });
    cx.run_until_parked();
    cx.update(|cx| {
        assert!(f.stores.runner.read(cx).busy.is_empty());
        assert_eq!(f.stores.notices.read(cx).errors(), ["boom: runner.stop"]);
    });
}

// ------------------------------------------------------- optimistic writes

#[gpui::test]
async fn reordering_is_applied_at_once_and_saved(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.boot(cx);
    cx.update(|cx| {
        f.stores.reorder_apps(1, vec![11, 10], cx);
        // Before the daemon answers: the new order is already there.
        let ids: Vec<i64> = f
            .stores
            .apps
            .read(cx)
            .apps(1)
            .iter()
            .map(|a| a.id)
            .collect();
        assert_eq!(ids, [11, 10]);
        f.stores.reorder_workspaces(vec![3, 1, 2], cx);
        assert_eq!(f.stores.workspaces.read(cx).ids(), [3, 1, 2]);
    });
    cx.run_until_parked();
    let d = f.daemon.lock().unwrap();
    let c = |m: &str| d.calls.iter().find(|(x, _)| x == m).unwrap().1.clone();
    assert_eq!(
        c("apps.reorder"),
        json!({"workspaceID": 1, "ids": [11, 10]})
    );
    assert_eq!(c("workspaces.reorder"), json!({"ids": [3, 1, 2]}));
}

#[gpui::test]
async fn a_failed_reorder_toasts_and_restores_the_saved_order(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.boot(cx);
    f.daemon.lock().unwrap().fail.insert("apps.reorder");
    f.daemon.lock().unwrap().fail.insert("workspaces.reorder");
    cx.update(|cx| {
        f.stores.reorder_apps(1, vec![11, 10], cx);
        f.stores.reorder_workspaces(vec![3, 2, 1], cx);
    });
    cx.run_until_parked();
    cx.update(|cx| {
        let ids: Vec<i64> = f
            .stores
            .apps
            .read(cx)
            .apps(1)
            .iter()
            .map(|a| a.id)
            .collect();
        assert_eq!(ids, [10, 11], "the saved order is back");
        assert_eq!(f.stores.workspaces.read(cx).ids(), [1, 2, 3]);
        let errors = f.stores.notices.read(cx).errors().len();
        assert_eq!(errors, 2);
    });
}

#[gpui::test]
async fn pinning_applies_at_once_and_a_failure_rolls_back(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.boot(cx);
    cx.update(|cx| {
        f.stores.set_pinned(3, true, cx);
        let order: Vec<i64> = f
            .stores
            .workspaces
            .read(cx)
            .ordered()
            .iter()
            .map(|w| w.id)
            .collect();
        assert_eq!(order, [2, 3, 1], "pinned first, each group in saved order");
    });
    cx.run_until_parked();
    assert_eq!(
        f.daemon
            .lock()
            .unwrap()
            .calls
            .iter()
            .find(|(m, _)| m == "workspaces.setPinned")
            .unwrap()
            .1,
        json!({"id": 3, "pinned": true})
    );

    // A refused pin is undone by the reload (the daemon still says unpinned).
    f.daemon.lock().unwrap().fail.insert("workspaces.setPinned");
    cx.update(|cx| f.stores.set_pinned(1, true, cx));
    cx.run_until_parked();
    cx.update(|cx| {
        assert!(!f.stores.workspaces.read(cx).get(1).unwrap().pinned);
        assert_eq!(f.stores.notices.read(cx).errors().len(), 1);
    });
}

// ----------------------------------------------------------------- routing

#[gpui::test]
async fn routes_follow_deletions_and_active_config_sets(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.boot(cx);
    f.open_app(cx, 1, 10);
    cx.update(|cx| {
        let r = f.stores.route(cx);
        assert_eq!(
            (r.workspace_id, r.app_id, r.tab, r.config_set_id),
            (Some(1), Some(10), Some(AppTab::Env), Some(100))
        );
    });
    // Another client activates a different config set: the route follows.
    f.daemon.lock().unwrap().apps.get_mut(&1).unwrap()[0] = app(10, 1, "web", 555);
    f.data_changed(cx, "app", &[10]);
    cx.update(|cx| assert_eq!(f.stores.route(cx).config_set_id, Some(555)));
    // The tab survives that.
    cx.update(|cx| f.stores.go_tab(AppTab::Logs, cx));
    f.daemon.lock().unwrap().apps.get_mut(&1).unwrap()[0] = app(10, 1, "web", 556);
    f.data_changed(cx, "app", &[10]);
    cx.update(|cx| {
        let r = f.stores.route(cx);
        assert_eq!((r.tab, r.config_set_id), (Some(AppTab::Logs), Some(556)));
    });
    // The app is deleted elsewhere: back to its workspace.
    f.daemon.lock().unwrap().apps.get_mut(&1).unwrap().remove(0);
    f.data_changed(cx, "app", &[10]);
    cx.update(|cx| assert_eq!(f.stores.route(cx), Route::workspace(1)));
    // The workspace is deleted: home, then the first remaining workspace.
    f.daemon.lock().unwrap().workspaces.remove(0);
    f.data_changed(cx, "workspace", &[1]);
    cx.update(|cx| assert_eq!(f.stores.route(cx), Route::workspace(2)));
}

#[gpui::test]
async fn navigation_helpers_and_history(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.boot(cx);
    cx.update(|cx| {
        f.stores.go_workspace(2, cx);
        assert_eq!(f.stores.route(cx), Route::workspace(2));
        // Unknown ids are ignored, like React's `if (!workspace) return`.
        f.stores.go_workspace(99, cx);
        f.stores.go_app(2, 10, AppTab::Env, cx);
        assert_eq!(f.stores.route(cx), Route::workspace(2));
        f.stores.go_app(2, 20, AppTab::Notes, cx);
        assert_eq!(f.stores.route(cx).tab, Some(AppTab::Notes));
        f.stores.go_tab(AppTab::Git, cx);
        assert_eq!(f.stores.route(cx).tab, Some(AppTab::Git));
        f.stores.go_home(cx);
    });
    cx.run_until_parked();
    // Home normalizes to the first workspace once data is loaded.
    cx.update(|cx| assert_eq!(f.stores.route(cx), Route::workspace(1)));
    cx.update(|cx| {
        f.stores.nav.update(cx, |n, cx| n.back(cx));
    });
    cx.run_until_parked();
    cx.update(|cx| assert_eq!(f.stores.route(cx).tab, Some(AppTab::Git)));
}

// ---------------------------------------------------------------- settings

#[gpui::test]
async fn settings_merge_over_defaults_and_roll_back_on_failure(cx: &mut TestAppContext) {
    let f = fixture(cx);
    cx.update(|cx| f.stores.settings.update(cx, |s, cx| s.load(cx)));
    cx.run_until_parked();
    cx.update(|cx| {
        let s = f.stores.settings.read(cx);
        assert!(s.ready);
        assert_eq!(s.get("shortcut.search"), Some("ctrl+k"), "server value");
        assert_eq!(s.get("shortcut.theme"), Some("d"), "default");
        assert!(s.is_on("notifications.on_idle"));
    });
    cx.update(|cx| {
        f.stores
            .settings
            .update(cx, |s, cx| s.set("notifications.on_idle", "0", cx))
    });
    cx.update(|cx| assert!(!f.stores.settings.read(cx).is_on("notifications.on_idle")));
    cx.run_until_parked();
    assert_eq!(
        f.daemon
            .lock()
            .unwrap()
            .calls
            .iter()
            .find(|(m, _)| m == "settings.set")
            .unwrap()
            .1,
        json!({"key": "notifications.on_idle", "value": "0"})
    );
    f.daemon.lock().unwrap().fail.insert("settings.set");
    cx.update(|cx| {
        f.stores
            .settings
            .update(cx, |s, cx| s.set("notifications.on_idle", "1", cx))
    });
    cx.run_until_parked();
    cx.update(|cx| {
        // The failed save is undone: still "0".
        assert!(!f.stores.settings.read(cx).is_on("notifications.on_idle"));
        assert_eq!(f.stores.notices.read(cx).errors().len(), 1);
    });
}

// ------------------------------------------------------- blueprint events

#[gpui::test]
async fn blueprint_events_reach_their_bus(cx: &mut TestAppContext) {
    let f = fixture(cx);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let s = seen.clone();
    cx.update(|cx| {
        cx.subscribe(
            &f.stores.blueprints,
            move |_, ev: &wm_api::types::BlueprintLogEvent, _| {
                s.lock().unwrap().push(ev.run_id.clone())
            },
        )
        .detach();
    });
    f.dispatch(
        cx,
        vec![LinkEvent::Daemon(UiEvent::Blueprint(
            wm_api::types::BlueprintLogEvent {
                run_id: "r1".into(),
                ..Default::default()
            },
        ))],
    );
    assert_eq!(*seen.lock().unwrap(), ["r1"]);
}

// -------------------------------------------------------------- dropped files

#[gpui::test]
async fn dropped_folders_become_apps_in_the_open_workspace(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.boot(cx);
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("my-project");
    std::fs::create_dir(&project).unwrap();
    let file = dir.path().join("not-a-folder.txt");
    std::fs::write(&file, "x").unwrap();
    cx.update(|cx| f.stores.go_workspace(2, cx));
    cx.update(|cx| f.stores.drop_paths(vec![project.clone(), file], cx));
    cx.run_until_parked();
    let d = f.daemon.lock().unwrap();
    let create = d.calls.iter().find(|(m, _)| m == "apps.create").unwrap();
    assert_eq!(create.1["workspaceID"], json!(2));
    assert_eq!(create.1["body"]["name"], json!("my-project"));
    assert_eq!(d.count("apps.create"), 1, "the file is refused, not added");
    drop(d);
    cx.update(|cx| {
        assert_eq!(
            f.stores.notices.read(cx).errors().len(),
            1,
            "one toast for the file"
        );
        assert!(
            f.stores
                .notices
                .read(cx)
                .log
                .iter()
                .any(|n| n.message.starts_with("Added"))
        );
    });
}
