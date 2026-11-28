//! Port of `daemon/hidden_env_test.go`, `env_options_test.go` and
//! `workspaceio_test.go`: the rules for private values, env options and bundle
//! export, all over the wire.

mod common;

use common::*;
use serde_json::{Value, json};
use wm_api::types as t;

#[tokio::test(flavor = "multi_thread")]
async fn agent_can_replace_hidden_env_value() {
    let s = TestServer::start().await;
    let agent = s.dial("agent").await;
    let (app, _p) = make_app(&agent).await;
    let gui = s.dial("gui").await;
    let created: t::EnvVar = ok(
        &gui,
        "envVars.create",
        json!({"appID": app.id, "body": {"key": "SECRET", "value": "original-secret", "private": true}}),
    )
    .await;
    for value in ["replacement", ""] {
        let result: t::EnvVar = ok(
            &agent,
            "envVars.update",
            json!({"id": created.id, "body": {"value": value}}),
        )
        .await;
        assert!(
            result.value.is_empty() && result.private,
            "update exposed the hidden value"
        );
        let stored: Vec<t::EnvVar> = ok(&gui, "envVars.list", json!({"appID": app.id})).await;
        assert!(
            stored.len() == 1 && stored[0].value == value && stored[0].private,
            "replacement was not stored with the hidden flag"
        );
    }
    // The MCP upsert also sends the existing key and may keep it hidden.
    let _: Value = ok(
        &agent,
        "envVars.update",
        json!({"id": created.id, "body": {"key": "SECRET", "value": "last-secret", "private": true}}),
    )
    .await;
    for body in [
        json!({"private": false}),
        json!({"value": "last-secret", "private": false}),
        json!({"key": "RENAMED", "value": "last-secret"}),
    ] {
        assert!(
            call::<Value>(
                &agent,
                "envVars.update",
                json!({"id": created.id, "body": body})
            )
            .await
            .is_err(),
            "agent could unhide or rename a hidden variable"
        );
    }
    let vars: Vec<t::EnvVar> = ok(&agent, "envVars.list", json!({"appID": app.id})).await;
    assert!(
        vars.len() == 1 && vars[0].value.is_empty() && vars[0].private && vars[0].key == "SECRET",
        "list exposed or changed the hidden variable"
    );
    let detail: t::ConfigSetDetail = ok(
        &agent,
        "configSets.detail",
        json!({"id": created.config_set_id}),
    )
    .await;
    assert!(detail.env_vars.len() == 1 && detail.env_vars[0].value.is_empty());
    // The GUI can still reveal the flag and read the last replacement.
    let result: t::EnvVar = ok(
        &gui,
        "envVars.update",
        json!({"id": created.id, "body": {"private": false}}),
    )
    .await;
    assert!(
        result.value == "last-secret" && !result.private,
        "GUI update failed"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn agent_can_delete_and_replace_hidden_items() {
    let s = TestServer::start().await;
    let agent = s.dial("agent").await;
    let (app, _p) = make_app(&agent).await;
    let gui = s.dial("gui").await;
    let v: t::EnvVar = ok(
        &gui,
        "envVars.create",
        json!({"appID": app.id, "body": {"key": "K", "value": "s", "private": true}}),
    )
    .await;
    let tpl: t::Template = ok(
        &gui,
        "templates.create",
        json!({"appID": app.id, "body": {"file_path": ".env.x", "content": "original", "private": true}}),
    )
    .await;
    // Replacing content works and keeps the template hidden.
    let out: t::Template = ok(
        &agent,
        "templates.update",
        json!({"id": tpl.id, "body": {"content": "new", "private": true}}),
    )
    .await;
    assert!(out.content.is_empty() && out.private);
    for body in [
        json!({"private": false}),
        json!({"content": "new", "private": false}),
        json!({"file_path": "other.txt", "content": "new"}),
    ] {
        assert!(
            call::<Value>(
                &agent,
                "templates.update",
                json!({"id": tpl.id, "body": body})
            )
            .await
            .is_err(),
            "agent could unhide or rename a hidden template"
        );
    }
    let stored: t::Template = ok(&gui, "templates.update", json!({"id": tpl.id, "body": {}})).await;
    assert!(stored.content == "new" && stored.private);
    // The list still names the hidden template, with its content blanked.
    let listed: Vec<t::Template> = ok(&agent, "templates.list", json!({"appID": app.id})).await;
    assert!(
        listed.len() == 1
            && listed[0].file_path == ".env.x"
            && listed[0].content.is_empty()
            && listed[0].private,
        "{listed:?}"
    );
    let _: Value = ok(&agent, "templates.delete", json!({"id": tpl.id})).await;
    let _: Value = ok(&agent, "envVars.delete", json!({"id": v.id})).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn agent_sees_shared_hidden_values_blanked() {
    let s = TestServer::start().await;
    let agent = s.dial("agent").await;
    let (app, _p) = make_app(&agent).await;
    let gui = s.dial("gui").await;
    let set: t::SharedSet = ok(
        &gui,
        "sharedSets.create",
        json!({"workspaceID": app.workspace_id, "name": "dev"}),
    )
    .await;
    let pwd: t::SharedEnvVar = ok(
        &gui,
        "sharedVars.create",
        json!({"setID": set.id, "body": {"key": "PASSWORD", "value": "s3cret", "private": true}}),
    )
    .await;
    let _url: t::SharedEnvVar = ok(
        &gui,
        "sharedVars.create",
        json!({"setID": set.id, "body": {"key": "URL", "value": "visible"}}),
    )
    .await;

    let detail: t::SharedSetDetail = ok(&agent, "sharedSets.get", json!({"id": set.id})).await;
    for v in &detail.vars {
        assert!(
            !(v.key == "PASSWORD" && !v.value.is_empty() || v.key == "URL" && v.value != "visible"),
            "agent saw {} = {}",
            v.key,
            v.value
        );
    }
    // It cannot unhide, rename or reuse the key of a hidden variable.
    for body in [
        json!({"private": false}),
        json!({"key": "RENAMED", "value": "visible"}),
    ] {
        assert!(
            call::<Value>(
                &agent,
                "sharedVars.update",
                json!({"id": pwd.id, "body": body})
            )
            .await
            .is_err(),
            "agent changed the visibility or name of a hidden shared variable"
        );
    }
    assert!(
        call::<Value>(
            &agent,
            "sharedVars.create",
            json!({"setID": set.id, "body": {"key": "PASSWORD", "value": "visible"}})
        )
        .await
        .is_err(),
        "agent overwrote a hidden shared variable by creating its key"
    );
    let updated: t::SharedEnvVar = ok(
        &agent,
        "sharedVars.update",
        json!({"id": pwd.id, "body": {"value": "rotated"}}),
    )
    .await;
    assert!(updated.value.is_empty() && updated.private);

    // Linked into an app, the agent still sees the hidden row blanked and cannot edit it.
    let sets: Vec<t::ConfigSet> = ok(&agent, "configSets.list", json!({"appID": app.id})).await;
    let _: Value = ok(
        &agent,
        "configSets.linkShared",
        json!({"id": sets[0].id, "body": {"shared_set_id": set.id}}),
    )
    .await;
    let vars: Vec<t::EnvVar> = ok(&agent, "envVars.list", json!({"appID": app.id})).await;
    let stored: Vec<t::EnvVar> = ok(&gui, "envVars.list", json!({"appID": app.id})).await;
    assert!(
        vars.len() == 2 && stored.len() == 2,
        "link did not create the rows"
    );
    for (i, v) in vars.iter().enumerate() {
        assert!(
            !(v.key == "PASSWORD" && !v.value.is_empty()),
            "agent saw the shared hidden value"
        );
        assert!(
            v.shared_var_id.is_some(),
            "row {} is not marked shared",
            v.key
        );
        if stored[i].key == "PASSWORD" {
            assert_eq!(
                stored[i].value, "rotated",
                "the replaced value did not reach the app row"
            );
        }
        assert!(
            call::<Value>(
                &agent,
                "envVars.update",
                json!({"id": v.id, "body": {"value": "visible"}})
            )
            .await
            .is_err(),
            "agent edited the shared row {} in the app",
            v.key
        );
    }
}

// ---- env options -----------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn env_var_options_selection() {
    let s = TestServer::start().await;
    let c = s.dial("agent").await;
    let (app, _p) = make_app(&c).await;
    let mut v: t::EnvVar = ok(
        &c,
        "envVars.create",
        json!({"appID": app.id, "body": {"key": "API_URL", "options": [
            {"label": "local", "value": "http://localhost"},
            {"label": "prod", "value": "https://prod"}]}}),
    )
    .await;
    assert!(
        v.selected == "local" && v.value == "http://localhost" && v.options.len() == 2,
        "first option should be selected by default: {v:?}"
    );

    v = ok(
        &c,
        "envVars.update",
        json!({"id": v.id, "body": {"selected": "prod"}}),
    )
    .await;
    assert!(v.selected == "prod" && v.value == "https://prod", "{v:?}");

    v = ok(
        &c,
        "envVars.update",
        json!({"id": v.id, "body": {"value": "https://prod2"}}),
    )
    .await;
    assert!(
        v.value == "https://prod2"
            && v.options[1].value == "https://prod2"
            && v.options[0].value == "http://localhost",
        "a value edit should change the selected option only: {v:?}"
    );

    // Replacing the options keeps the choice while its label exists, else the first.
    v = ok(
        &c,
        "envVars.update",
        json!({"id": v.id, "body": {"options": [{"label": "prod", "value": "p"}, {"label": "dev", "value": "d"}]}}),
    )
    .await;
    assert!(v.selected == "prod" && v.value == "p", "{v:?}");
    v = ok(
        &c,
        "envVars.update",
        json!({"id": v.id, "body": {"options": [{"label": "dev", "value": "d"}]}}),
    )
    .await;
    assert!(v.selected == "dev" && v.value == "d", "{v:?}");

    // Bad input is refused.
    for body in [
        json!({"selected": "nope"}),
        json!({"options": [{"label": "a"}, {"label": "a"}]}),
        json!({"options": [{"label": " "}]}),
    ] {
        assert!(
            call::<Value>(
                &c,
                "envVars.update",
                json!({"id": v.id, "body": body.clone()})
            )
            .await
            .is_err(),
            "accepted {body}"
        );
    }

    // An empty list turns it back into a plain value that keeps the current one.
    v = ok(
        &c,
        "envVars.update",
        json!({"id": v.id, "body": {"options": []}}),
    )
    .await;
    assert!(
        v.options.is_empty() && v.selected.is_empty() && v.value == "d",
        "{v:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn hidden_env_options_stay_hidden() {
    let s = TestServer::start().await;
    let agent = s.dial("agent").await;
    let (app, _p) = make_app(&agent).await;
    let gui = s.dial("gui").await;
    let opts = json!([{"label": "a", "value": "secret-a"}, {"label": "b", "value": "secret-b"}]);
    let v: t::EnvVar = ok(
        &gui,
        "envVars.create",
        json!({"appID": app.id, "body": {"key": "SECRET", "options": opts, "private": true}}),
    )
    .await;
    let list: Vec<t::EnvVar> = ok(&agent, "envVars.list", json!({"appID": app.id})).await;
    for e in &list {
        assert!(e.value.is_empty(), "agent saw the hidden value");
        for o in &e.options {
            assert!(o.value.is_empty() && !o.label.is_empty(), "{:?}", e.options);
        }
    }
    let detail: t::ConfigSetDetail =
        ok(&agent, "configSets.detail", json!({"id": v.config_set_id})).await;
    for o in &detail.env_vars[0].options {
        assert!(o.value.is_empty(), "config detail exposed an option value");
    }
    for body in [
        json!({"selected": "b"}),
        json!({"options": opts}),
        json!({"value": "x", "selected": "b"}),
    ] {
        assert!(
            call::<Value>(
                &agent,
                "envVars.update",
                json!({"id": v.id, "body": body.clone()})
            )
            .await
            .is_err(),
            "agent changed a hidden choice: {body}"
        );
    }
    // A plain value replacement is still allowed and lands on the selected option.
    let _: Value = ok(
        &agent,
        "envVars.update",
        json!({"id": v.id, "body": {"value": "x"}}),
    )
    .await;
    let stored: Vec<t::EnvVar> = ok(&gui, "envVars.list", json!({"appID": app.id})).await;
    let got = &stored[0];
    assert!(
        got.selected == "a"
            && got.value == "x"
            && got.options[0].value == "x"
            && got.options[1].value == "secret-b",
        "{got:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn copy_keeps_env_options() {
    let s = TestServer::start().await;
    let c = s.dial("agent").await;
    let (app, _p) = make_app(&c).await;
    let _: Value = ok(
        &c,
        "envVars.create",
        json!({"appID": app.id, "body": {"key": "K", "selected": "y", "options": [
            {"label": "x", "value": "1"}, {"label": "y", "value": "2"}]}}),
    )
    .await;
    let sets: Vec<t::ConfigSet> = ok(&c, "configSets.list", json!({"appID": app.id})).await;
    assert_eq!(sets.len(), 1);
    let copy: t::ConfigSet = ok(
        &c,
        "configSets.create",
        json!({"appID": app.id, "body": {"name": "copy", "activate": false,
               "copy_from_id": sets[0].id, "parts": {"env": true}}}),
    )
    .await;
    let vars: Vec<t::EnvVar> = ok(
        &c,
        "envVars.list",
        json!({"appID": app.id, "configSetID": copy.id}),
    )
    .await;
    assert_eq!(vars.len(), 1);
    assert!(
        vars[0].selected == "y" && vars[0].value == "2" && vars[0].options.len() == 2,
        "copy lost the options: {:?}",
        vars[0]
    );
}

// ---- export ----------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn workspace_export_keeps_secrets_from_agents() {
    let s = TestServer::start().await;
    let agent = s.dial("agent").await;
    let (app, _p) = make_app(&agent).await;
    let gui = s.dial("gui").await;
    let _: Value = ok(
        &gui,
        "envVars.create",
        json!({"appID": app.id, "body": {"key": "SECRET", "value": "s3cret", "private": true}}),
    )
    .await;

    async fn export(c: &wm_rpc::Client, ws: i64, mode: &str) -> t::WorkspaceBundle {
        ok(
            c,
            "workspaces.export",
            json!({"id": ws, "options": {"secrets": mode}}),
        )
        .await
    }
    let text = |b: &t::WorkspaceBundle| serde_json::to_string(b).unwrap();
    for mode in ["", "placeholder", "include"] {
        let b = export(&agent, app.workspace_id, mode).await;
        assert!(
            !text(&b).contains("s3cret") && b.secrets == t::SECRETS_PLACEHOLDER,
            "agent export ({mode:?}) leaked or kept mode {:?}",
            b.secrets
        );
    }
    assert!(
        text(&export(&gui, app.workspace_id, "include").await).contains("s3cret"),
        "the GUI's include export should carry the value"
    );
    assert!(
        !text(&export(&gui, app.workspace_id, "").await).contains("s3cret"),
        "the default GUI export must not carry the value"
    );

    let b = export(&gui, app.workspace_id, "").await;
    let res: t::WorkspaceImportResult = ok(
        &gui,
        "workspaces.import",
        json!({"bundle": b, "options": {"name": "copy"}}),
    )
    .await;
    assert!(res.workspace_id != 0 && res.app_ids.len() == 1, "{res:?}");
}
