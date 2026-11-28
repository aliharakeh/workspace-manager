//! Port of `daemon/daemon_test.go` (minus the runner session, in `runner.rs`),
//! `daemon/start_test.go`, `configset_target_test.go`: the protocol, the
//! hello gate, GUI-only methods, `dataChanged` ids and the TCP token.

mod common;

use std::time::Duration;

use common::*;
use serde_json::{Value, json};
use wm_api::types as t;
use wm_api::{DataChanged, Kind, SubscribeInput};
use wm_rpc::{Client, Conn, Subscription};

async fn wait_data_changed(sub: &mut Subscription, entity: &str) -> DataChanged {
    let fut = async {
        loop {
            let raw = sub.recv_raw().await.expect("subscription ended");
            if raw["type"] != "dataChanged" {
                continue;
            }
            let d: DataChanged = serde_json::from_value(raw["data"].clone()).unwrap();
            if d.entity == entity {
                return d;
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(30), fut)
        .await
        .expect("timed out waiting for an event")
}

#[tokio::test(flavor = "multi_thread")]
async fn agent_client_cannot_see_hidden_values() {
    let s = TestServer::start().await;
    let c = s.dial("agent").await;
    let (app, _p) = make_app(&c).await;
    let _: Value = ok(
        &c,
        "envVars.create",
        json!({"appID": app.id, "body": {"key": "SECRET", "private": true}}),
    )
    .await;
    let vars: Vec<t::EnvVar> = ok(&c, "envVars.list", json!({"appID": app.id})).await;
    let v = vars
        .iter()
        .find(|v| v.key == "SECRET")
        .expect("missing var");
    assert_eq!(v.value, "");
}

#[tokio::test(flavor = "multi_thread")]
async fn unnamed_client_is_treated_as_agent() {
    let s = TestServer::start().await;
    let c = s.dial("agent").await;
    let (app, _p) = make_app(&c).await;
    let _: Value = ok(
        &c,
        "envVars.create",
        json!({"appID": app.id, "body": {"key": "SECRET", "value": "s3cret", "private": true}}),
    )
    .await;

    let unnamed = s.dial("").await;
    assert_eq!(unnamed.kind(), "agent");
    let vars: Vec<t::EnvVar> = ok(&unnamed, "envVars.list", json!({"appID": app.id})).await;
    assert_eq!(vars.len(), 1);
    assert_eq!(vars[0].value, "");

    // A raw hello with no kind at all (what an old client sends) is an agent
    // too: GUI-only methods are refused and values stay hidden.
    let raw = Conn::dial(&s.socket).await.unwrap();
    let _: Value = raw
        .call("hello", &json!({"version": "test"}))
        .await
        .unwrap();
    let err = raw
        .call::<Value, _>("settings.get", &Value::Null)
        .await
        .unwrap_err();
    assert_eq!(err.kind(), Kind::Unavailable);
    let vars: Vec<t::EnvVar> = raw
        .call("envVars.list", &json!({"appID": app.id}))
        .await
        .unwrap();
    assert_eq!(vars[0].value, "");
}

#[tokio::test(flavor = "multi_thread")]
async fn calls_before_hello_are_refused() {
    let s = TestServer::start().await;
    let raw = Conn::dial(&s.socket).await.unwrap();
    let err = raw
        .call::<Vec<t::Workspace>, _>("workspaces.list", &Value::Null)
        .await
        .expect_err("an un-hellod client called workspaces.list");
    assert_eq!(err.kind(), Kind::Unavailable);

    // The same connection works once it has handshaked.
    let _: Value = raw
        .call("hello", &json!({"kind": "agent", "version": "test"}))
        .await
        .unwrap();
    let _: Vec<t::Workspace> = raw.call("workspaces.list", &Value::Null).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn unknown_method_fails() {
    let s = TestServer::start().await;
    let c = s.dial("agent").await;
    assert!(
        call::<Value>(&c, "nope.notAMethod", Value::Null)
            .await
            .is_err()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn writes_are_announced_as_data_changed() {
    let s = TestServer::start().await;
    let c = s.dial("agent").await;
    let (app, _p) = make_app(&c).await;
    let mut events = c
        .subscribe(&SubscribeInput {
            types: vec!["dataChanged".into()],
            apps: vec![],
        })
        .await
        .unwrap();

    // Deleting an app reports its id.
    let _: Value = ok(&c, "apps.delete", json!({"id": app.id})).await;
    let deleted = wait_data_changed(&mut events, "app").await;
    assert!(deleted.ids.contains(&app.id), "ids {:?}", deleted.ids);

    // A write to an app's own data reports the app id, not the row's or the
    // config set's id. A second config set makes those ids differ.
    let (other, _p2) = make_app(&c).await;
    let set: t::ConfigSet = ok(
        &c,
        "configSets.create",
        json!({"appID": other.id, "body": {"name": "extra"}}),
    )
    .await;
    assert_ne!(set.id, other.id, "the test needs ids that differ");
    let created: t::EnvVar = ok(
        &c,
        "envVars.create",
        json!({"appID": other.id, "body": {"key": "PORT", "value": "3000", "private": false}}),
    )
    .await;
    let got = wait_data_changed(&mut events, "envVar").await;
    assert!(got.ids.contains(&other.id), "create ids {:?}", got.ids);

    let _: Value = ok(
        &c,
        "envVars.update",
        json!({"id": created.id, "body": {"value": "4000"}}),
    )
    .await;
    let updated = wait_data_changed(&mut events, "envVar").await;
    assert!(updated.ids.contains(&other.id) && !updated.ids.contains(&set.id));

    let _: Value = ok(&c, "envVars.delete", json!({"id": created.id})).await;
    let removed = wait_data_changed(&mut events, "envVar").await;
    assert!(removed.ids.contains(&other.id) && !removed.ids.contains(&set.id));
}

#[tokio::test(flavor = "multi_thread")]
async fn data_folder_is_the_databases() {
    // Go: TestDataFolderIsolation. The socket, endpoint and database all live
    // in the folder the database was opened in.
    let s = TestServer::start().await;
    assert!(s.dir.path().join(wm_db::DB_FILE).exists());
    assert_eq!(s.daemon.socket_path(), s.dir.path().join("wmd.sock"));
    let c = s.dial("agent").await;
    assert_eq!(c.info().data_dir, s.dir.path().to_string_lossy());
}

#[tokio::test(flavor = "multi_thread")]
async fn apply_changes_writes_and_skips_hidden() {
    let s = TestServer::start().await;
    let c = s.dial("agent").await;
    let (app, _p) = make_app(&c).await;
    for v in [
        json!({"key": "PORT", "value": "1", "private": false}),
        json!({"key": "SECRET", "value": "secret", "private": true}),
    ] {
        let _: Value = ok(&c, "envVars.create", json!({"appID": app.id, "body": v})).await;
    }
    let sets: Vec<t::ConfigSet> = ok(&c, "configSets.list", json!({"appID": app.id})).await;
    assert!(!sets.is_empty());
    let params = json!({
        "appID": app.id,
        "configSetID": sets[0].id,
        "patch": {"env": {"upsert": [
            {"key": "PORT", "value": "2"},
            {"key": "SECRET", "value": "leaked"},
            {"key": "NEW", "value": "x"}
        ]}}
    });
    // Agent clients cannot apply changes; only the GUI can.
    assert!(
        call::<Value>(&c, "configSets.applyChanges", params.clone())
            .await
            .is_err()
    );
    let gui = s.dial("gui").await;
    let _: Value = ok(&gui, "configSets.applyChanges", params).await;
    let vars: Vec<t::EnvVar> = ok(&gui, "envVars.list", json!({"appID": app.id})).await;
    let get = |k: &str| vars.iter().find(|v| v.key == k).map(|v| v.value.clone());
    assert_eq!(get("PORT").as_deref(), Some("2"));
    assert_eq!(get("NEW").as_deref(), Some("x"));
    assert_eq!(get("SECRET").as_deref(), Some("secret"));
}

#[tokio::test(flavor = "multi_thread")]
async fn gui_only_methods() {
    let s = TestServer::start().await;
    let agent = s.dial("agent").await;
    let (app, proj) = make_app(&agent).await;
    let gui = s.dial("gui").await;

    for method in ["settings.get", "worktreeLinks.get", "runner.startIn"] {
        let err = call::<Value>(&agent, method, json!({"appID": app.id}))
            .await
            .expect_err(method);
        assert_eq!(err.kind(), Kind::Unavailable, "{method}");
    }
    let _: Value = ok(&gui, "settings.get", Value::Null).await;

    let saved: Vec<String> = ok(
        &gui,
        "worktreeLinks.save",
        json!({"appID": app.id, "paths": ["node_modules"]}),
    )
    .await;
    let got: Vec<String> = ok(&gui, "worktreeLinks.get", json!({"appID": app.id})).await;
    assert_eq!(got, saved);

    // A folder that does not exist is refused before anything starts.
    let missing = proj.path().join("missing");
    assert!(
        call::<Value>(
            &gui,
            "runner.startIn",
            json!({"appID": app.id, "kind": "dev", "dir": missing})
        )
        .await
        .is_err()
    );

    // Git is not a daemon method any more.
    assert!(
        call::<Value>(&gui, "git.info", json!({"appID": app.id}))
            .await
            .is_err()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn tcp_endpoint_needs_the_token() {
    let s = TestServer::start().await;
    let ep = wm_rpc::read_endpoint(&s.dir.path().join("wmd.endpoint")).expect("endpoint file");
    assert!(!ep.addr.is_empty() && !ep.token.is_empty());

    async fn dial(addr: &str, token: &str) -> Result<Conn, wm_rpc::RpcError> {
        let c = Conn::dial_tcp(addr).await.unwrap();
        let r: Result<Value, _> = c
            .call(
                "hello",
                &json!({"kind": "gui", "version": "test", "token": token}),
            )
            .await;
        match r {
            Ok(_) => Ok(c),
            Err(e) => {
                c.close();
                Err(e)
            }
        }
    }
    assert!(
        dial(&ep.addr, "wrong").await.is_err(),
        "wrong token accepted"
    );
    let c = dial(&ep.addr, &ep.token)
        .await
        .expect("hello with the token");
    let _: Vec<t::Workspace> = c.call("workspaces.list", &Value::Null).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn operations_target_any_config_set() {
    let s = TestServer::start().await;
    let c = s.dial("agent").await;
    let (app, _p) = make_app(&c).await;
    let other: t::ConfigSet = ok(
        &c,
        "configSets.create",
        json!({"appID": app.id, "body": {"name": "other", "activate": false}}),
    )
    .await;
    let _: Value = ok(
        &c,
        "envVars.create",
        json!({"appID": app.id, "configSetID": other.id, "body": {"key": "K", "value": "v"}}),
    )
    .await;
    let _: Value = ok(
        &c,
        "templates.create",
        json!({"appID": app.id, "configSetID": other.id, "body": {"file_path": "a.txt", "content": "tpl"}}),
    )
    .await;
    let _: Value = ok(
        &c,
        "runConfig.save",
        json!({"appID": app.id, "configSetID": other.id, "kind": "dev",
               "body": {"mode": "parallel", "commands": [{"command": "echo hi"}]}}),
    )
    .await;

    let vars: Vec<t::EnvVar> = ok(
        &c,
        "envVars.list",
        json!({"appID": app.id, "configSetID": other.id}),
    )
    .await;
    assert_eq!(vars.len(), 1);
    let tpls: Vec<t::Template> = ok(
        &c,
        "templates.list",
        json!({"appID": app.id, "configSetID": other.id}),
    )
    .await;
    assert_eq!(tpls.len(), 1);
    let cfg: t::RunConfig = ok(
        &c,
        "runConfig.get",
        json!({"appID": app.id, "configSetID": other.id, "kind": "dev"}),
    )
    .await;
    assert_eq!(cfg.commands.len(), 1);

    // The active set was never touched.
    let vars: Vec<t::EnvVar> = ok(&c, "envVars.list", json!({"appID": app.id})).await;
    assert!(vars.is_empty());
    let tpls: Vec<t::Template> = ok(&c, "templates.list", json!({"appID": app.id})).await;
    assert!(tpls.is_empty());
    // An unknown config set is refused.
    assert!(
        call::<Value>(
            &c,
            "envVars.list",
            json!({"appID": app.id, "configSetID": 999999})
        )
        .await
        .is_err()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn server_stop_ends_the_daemon() {
    let s = TestServer::start().await;
    let c = s.dial("agent").await;
    let _: Value = ok(&c, "server.stop", Value::Null).await;
    let closed = tokio::time::timeout(Duration::from_secs(10), c.closed()).await;
    assert!(
        closed.is_ok(),
        "the connection stayed open after server.stop"
    );
    let _: &Client = &c;
}
