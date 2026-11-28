//! Port of `TestRunnerSessionOverTheProtocol` (`daemon/daemon_test.go`): a run
//! session, its events and its output buffer, through a real socket.

mod common;

use std::time::Duration;

use common::*;
use serde_json::{Value, json};
use wm_api::types as t;
use wm_api::{Kind, SubscribeInput};

#[tokio::test(flavor = "multi_thread")]
async fn runner_session_over_the_protocol() {
    // The command prints a ready URL and then stays up until it is stopped,
    // so the session is alive for the conflict check below.
    let mut run_command = String::from("echo Local: http://localhost:9998");
    if cfg!(windows) {
        run_command.push_str(" && timeout /t 60 /nobreak > nul");
    } else {
        run_command.push_str(" && sleep 60");
    }

    let s = TestServer::start().await;
    let c = s.dial("agent").await;
    let (app, _p) = make_app(&c).await;

    let _: Value = ok(
        &c,
        "runConfig.save",
        json!({"appID": app.id, "kind": "dev", "body": {"commands": [{"command": run_command}]}}),
    )
    .await;

    let mut events = c
        .subscribe(&SubscribeInput {
            types: vec!["runnerEvent".into()],
            apps: vec![app.id],
        })
        .await
        .unwrap();

    let started: t::StatusEvent = ok(&c, "runner.run", json!({"appID": app.id})).await;
    assert!(started.running, "the session did not start: {started:?}");

    // The runner detects the URL in the output and reports it on the next
    // status event.
    let wait = async {
        loop {
            let raw = events.recv_raw().await.expect("subscription ended");
            let Ok(ev) = serde_json::from_value::<t::StatusEvent>(raw["data"].clone()) else {
                continue;
            };
            if ev.event_type != "status" {
                continue;
            }
            if ev
                .processes
                .iter()
                .any(|p| p.urls.iter().any(|u| u.contains("9998")))
            {
                return ev;
            }
        }
    };
    let status = tokio::time::timeout(Duration::from_secs(30), wait)
        .await
        .expect("timed out waiting for the ready URL");
    assert!(
        !status.processes.is_empty(),
        "no processes in the status event"
    );

    // A second run while the session is alive is a conflict.
    let err = call::<Value>(
        &c,
        "runner.run",
        json!({"appID": app.id, "configSetID": started.config_set_id}),
    )
    .await
    .expect_err("second run");
    assert_eq!(err.kind(), Kind::Conflict, "{err}");

    // The output buffer holds what the command printed.
    let out: t::RunnerOutput = ok(
        &c,
        "runner.output",
        json!({"appID": app.id, "commandID": started.processes[0].command_id}),
    )
    .await;
    assert!(!out.data.is_empty(), "the output buffer is empty");

    let _: Value = ok(&c, "runner.stop", json!({"appID": app.id})).await;
}
