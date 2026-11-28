//! GPUI tests of the config set views against a scripted daemon.

use std::sync::{Arc, Mutex};

use gpui::{AppContext as _, TestAppContext};
use serde_json::{Value, json};
use wm_api::types::App as AppRow;

use super::link_shared::{LinkSharedDialog, LinkSharedParams};
use super::shared_config::SharedConfigDialog;
use super::switcher::{ConfigSetSwitcher, activate_set};
use crate::link::Link;
use crate::local::LocalStore;
use crate::panels::PanelCtx;
use crate::state::{AppStoreEvent, Stores};

type Calls = Arc<Mutex<Vec<(String, Value)>>>;

fn app_json(active: i64) -> Value {
    json!({"id": 10, "workspace_id": 1, "name": "web", "active_config_set_id": active})
}

fn daemon() -> (Link, Calls) {
    let calls: Calls = Arc::default();
    let c = calls.clone();
    let link = Link::fake(move |method, params| {
        c.lock().unwrap().push((method.to_string(), params.clone()));
        Ok(match method {
            "configSets.list" => json!([
                {"id": 100, "app_id": 10, "name": "default"},
                {"id": 101, "app_id": 10, "name": "staging", "shared_set_id": 5, "shared_set_name": "dev"}
            ]),
            "configSets.activate" => json!({
                "id": params["id"], "app_id": 10, "name": "staging", "app": app_json(101)
            }),
            "sharedSets.list" => json!([
                {"id": 5, "workspace_id": 1, "name": "dev"},
                {"id": 6, "workspace_id": 1, "name": "prod"}
            ]),
            "sharedSets.get" => json!({
                "id": params["id"], "workspace_id": 1, "name": "dev",
                "vars": [{"id": 50, "set_id": 5, "key": "DB", "value": "x", "used_by": [
                    {"app_id": 10, "app_name": "web", "config_set_id": 101, "config_set_name": "staging"}
                ]}]
            }),
            "sharedVars.create" => json!({"id": 51, "set_id": 5, "key": "NEW", "value": "1"}),
            _ => json!({"ok": true}),
        })
    });
    (link, calls)
}

fn stores(cx: &mut TestAppContext) -> (Stores, Calls, tempfile::TempDir) {
    let (link, calls) = daemon();
    let dir = tempfile::tempdir().unwrap();
    let local = LocalStore::load(dir.path());
    let stores = cx.update(|cx| {
        gpui_component::init(cx);
        Stores::new(link, local, cx)
    });
    cx.update(|cx| {
        let app: AppRow = serde_json::from_value(app_json(100)).unwrap();
        stores
            .apps
            .update(cx, |a, cx| a.set_workspace(1, vec![app], cx));
    });
    (stores, calls, dir)
}

fn count(calls: &Calls, method: &str) -> usize {
    calls
        .lock()
        .unwrap()
        .iter()
        .filter(|(m, _)| m == method)
        .count()
}

#[gpui::test]
async fn switcher_loads_sets_and_activation_updates_the_app(cx: &mut TestAppContext) {
    let (stores, calls, _dir) = stores(cx);
    let ctx = PanelCtx {
        stores: stores.clone(),
        workspace_id: Some(1),
        app_id: Some(10),
    };
    let view = cx.new(|cx| ConfigSetSwitcher::new(&ctx, cx));
    cx.run_until_parked();
    assert_eq!(count(&calls, "configSets.list"), 1);

    cx.update(|cx| activate_set(&stores, 101, cx));
    cx.run_until_parked();
    assert_eq!(count(&calls, "configSets.activate"), 1);
    let active = cx.update(|cx| stores.apps.read(cx).find(10).unwrap().active_config_set_id);
    assert_eq!(active, Some(101));

    // Another client changing config sets refetches the list.
    cx.update(|cx| {
        stores
            .apps
            .update(cx, |a, cx| a.signal_app_data("configSet", cx))
    });
    cx.run_until_parked();
    assert_eq!(count(&calls, "configSets.list"), 2);
    // Other entities do not.
    cx.update(|cx| {
        stores
            .apps
            .update(cx, |a, cx| a.signal_app_data("envVar", cx))
    });
    cx.run_until_parked();
    assert_eq!(count(&calls, "configSets.list"), 2);
    drop(view);
}

#[gpui::test]
async fn shared_config_loads_the_first_set_and_follows_shared_changes(cx: &mut TestAppContext) {
    let (stores, calls, _dir) = stores(cx);
    let (view, vcx) =
        cx.add_window_view(|window, cx| SharedConfigDialog::new(&stores, 1, "Alpha", window, cx));
    vcx.run_until_parked();
    assert_eq!(count(&calls, "sharedSets.list"), 1);
    // The first set is selected and its variables fetched.
    let got = calls
        .lock()
        .unwrap()
        .iter()
        .find(|(m, _)| m == "sharedSets.get")
        .cloned();
    assert_eq!(got.unwrap().1["id"], 5);

    // A shared write for this workspace reloads in place; another one does not.
    vcx.update(|_, cx| {
        stores.apps.update(cx, |a, cx| a.signal_shared(vec![1], cx));
    });
    vcx.run_until_parked();
    assert_eq!(count(&calls, "sharedSets.list"), 2);
    vcx.update(|_, cx| {
        stores
            .apps
            .update(cx, |a, cx| a.signal_shared(vec![99], cx));
    });
    vcx.run_until_parked();
    assert_eq!(count(&calls, "sharedSets.list"), 2);
    drop(view);
}

#[gpui::test]
async fn adding_a_shared_variable_requires_a_key_and_sends_the_value(cx: &mut TestAppContext) {
    let (stores, calls, _dir) = stores(cx);
    let (view, vcx) =
        cx.add_window_view(|window, cx| SharedConfigDialog::new(&stores, 1, "Alpha", window, cx));
    vcx.run_until_parked();

    // No key: nothing is sent.
    view.update_in(vcx, |d, window, cx| d.add_var_for_test(window, cx));
    vcx.run_until_parked();
    assert_eq!(count(&calls, "sharedVars.create"), 0);

    view.update_in(vcx, |d, window, cx| {
        d.set_new_var_for_test("  NEW ", "1", window, cx);
        d.add_var_for_test(window, cx);
    });
    vcx.run_until_parked();
    let sent = calls
        .lock()
        .unwrap()
        .iter()
        .find(|(m, _)| m == "sharedVars.create")
        .cloned()
        .unwrap();
    assert_eq!(sent.1["setID"], 5);
    assert_eq!(sent.1["body"]["key"], "NEW");
    assert_eq!(sent.1["body"]["value"], "1");
    // The list is refetched afterwards.
    assert!(count(&calls, "sharedSets.list") >= 2);
}

#[gpui::test]
async fn link_dialog_picks_the_current_set_and_sends_the_link(cx: &mut TestAppContext) {
    let (stores, calls, _dir) = stores(cx);
    let linked = Arc::new(Mutex::new(0));
    let l = linked.clone();
    let params = LinkSharedParams {
        workspace_id: 1,
        config_set_id: 101,
        config_set_name: "staging".into(),
        current_set_id: Some(6),
        own_keys: vec!["DB".into()],
        on_linked: std::rc::Rc::new(move |_| *l.lock().unwrap() += 1),
    };
    let view = cx.new(|cx| LinkSharedDialog::new(&stores, params, cx));
    let v2 = view.clone();
    let window = cx.add_window(move |window, cx| gpui_component::Root::new(v2, window, cx));
    let vcx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
    vcx.run_until_parked();
    // The linked set (6) is chosen first, and its variables fetched.
    let got = calls
        .lock()
        .unwrap()
        .iter()
        .find(|(m, _)| m == "sharedSets.get")
        .cloned();
    assert_eq!(got.unwrap().1["id"], 6);
    // Same set: Link stays off until another one is picked.
    assert!(!view.read_with(vcx, |d, _| d.can_save_for_test()));
    view.update(vcx, |d, cx| d.pick_for_test(5, cx));
    vcx.run_until_parked();
    // DB clashes with an own variable: replacing must be ticked first.
    assert!(!view.read_with(vcx, |d, _| d.can_save_for_test()));
    view.update(vcx, |d, cx| d.set_replace_for_test(true, cx));
    assert!(view.read_with(vcx, |d, _| d.can_save_for_test()));
    view.update_in(vcx, |d, window, cx| d.save_for_test(window, cx));
    vcx.run_until_parked();
    let sent = calls
        .lock()
        .unwrap()
        .iter()
        .find(|(m, _)| m == "configSets.linkShared")
        .cloned()
        .unwrap();
    assert_eq!(sent.1["id"], 101);
    assert_eq!(sent.1["body"]["shared_set_id"], 5);
    assert_eq!(sent.1["body"]["replace"], true);
    assert_eq!(*linked.lock().unwrap(), 1);
}

#[test]
fn event_type_is_comparable() {
    // The panel relies on this event shape from the app store.
    assert_eq!(
        AppStoreEvent::SharedChanged { ids: vec![1] },
        AppStoreEvent::SharedChanged { ids: vec![1] }
    );
}
