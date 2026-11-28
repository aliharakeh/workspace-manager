//! The real executable in `daemon` mode must exit promptly after `server.stop`
//! and after idle exit, even with clients still connected, and must release its
//! lock, socket and endpoint files (port of the lifecycle in `daemon/daemon.go`).

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use wm_rpc::{Client, Options, Transport};

const EXIT_WITHIN: Duration = Duration::from_secs(2);

fn spawn_daemon(data: &Path, idle: Option<&str>) -> Child {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_workspace-manager"));
    cmd.arg("daemon")
        .env("WM_DATA_DIR", data)
        .env_remove("WM_SOCKET")
        .env_remove("WM_DAEMON")
        .env_remove("WM_DAEMON_IDLE")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit());
    if let Some(i) = idle {
        cmd.env("WM_DAEMON_IDLE", i);
    }
    cmd.spawn().unwrap()
}

fn wait_for_endpoint(data: &Path, child: &mut Child) {
    let ep = data.join("wmd.endpoint");
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        if let Some(st) = child.try_wait().unwrap() {
            panic!("daemon exited early: {st}");
        }
        if ep.exists() && data.join("wmd.sock").exists() {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = child.kill();
    panic!("daemon did not start");
}

/// Waits for the process to exit; returns how long it took.
fn wait_exit(child: &mut Child, limit: Duration) -> Duration {
    let start = Instant::now();
    loop {
        if child.try_wait().unwrap().is_some() {
            return start.elapsed();
        }
        if start.elapsed() > limit {
            let _ = child.kill();
            let _ = child.wait();
            panic!("daemon still running {limit:?} after it should have stopped");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn assert_released(data: &Path) {
    assert!(!data.join("wmd.sock").exists(), "socket file left behind");
    assert!(
        !data.join("wmd.endpoint").exists(),
        "endpoint file left behind"
    );
    // The lock is free again: a new daemon can take it.
    let f = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(data.join("wmd.lock"))
        .unwrap();
    assert!(f.try_lock().is_ok(), "lock still held");
}

async fn dial(data: &Path, transport: Transport) -> Client {
    Client::dial(Options {
        kind: "gui".into(),
        socket: Some(data.join("wmd.sock")),
        transport,
        ..Default::default()
    })
    .await
    .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn server_stop_exits_with_clients_connected() {
    // Short path: AF_UNIX paths are limited to ~108 characters.
    let data = tempfile::Builder::new().prefix("wm").tempdir().unwrap();
    let mut child = spawn_daemon(data.path(), None);
    wait_for_endpoint(data.path(), &mut child);

    let unix = dial(data.path(), Transport::Unix).await;
    let tcp = dial(data.path(), Transport::Tcp).await;
    // A second unix client that stays idle through the shutdown.
    let lingering = dial(data.path(), Transport::Unix).await;
    let _ = lingering.subscribe(&Default::default()).await.unwrap();
    let r: Value = tcp.call("workspaces.list", &json!({})).await.unwrap();
    assert!(r.is_array() || r.is_null());

    let stopped: Value = unix.call("server.stop", &json!({})).await.unwrap();
    assert_eq!(stopped["ok"], json!(true));

    let took = tokio::task::spawn_blocking(move || {
        let t = wait_exit(&mut child, EXIT_WITHIN);
        (t, child)
    })
    .await
    .unwrap()
    .0;
    eprintln!("exited {took:?} after server.stop");
    assert_released(data.path());
    drop((unix, tcp, lingering));
}

#[tokio::test(flavor = "multi_thread")]
async fn idle_exit_releases_everything() {
    let data = tempfile::Builder::new().prefix("wm").tempdir().unwrap();
    let mut child = spawn_daemon(data.path(), Some("1s"));
    wait_for_endpoint(data.path(), &mut child);

    // A connection that opened and closed: idle starts from the last activity
    // and no client is connected, so the daemon leaves by itself.
    let c = dial(data.path(), Transport::Unix).await;
    c.close();
    drop(c);

    // The idle watcher ticks every quarter of a short idle limit.
    let start = Instant::now();
    tokio::task::spawn_blocking(move || wait_exit(&mut child, Duration::from_secs(5)))
        .await
        .unwrap();
    eprintln!("idle exit after {:?}", start.elapsed());
    assert_released(data.path());
}

/// A live run session (PTY, reader and waiter threads) must not keep the
/// process alive after `server.stop`.
#[tokio::test(flavor = "multi_thread")]
async fn server_stop_exits_with_a_running_app() {
    let data = tempfile::Builder::new().prefix("wm").tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let mut child = spawn_daemon(data.path(), None);
    wait_for_endpoint(data.path(), &mut child);

    let c = dial(data.path(), Transport::Unix).await;
    let ws: Value = c
        .call("workspaces.create", &json!({"name": "ws"}))
        .await
        .unwrap();
    let app: Value = c
        .call(
            "apps.create",
            &json!({"workspaceID": ws["id"], "body": {"name": "app", "project_path": project.path()}}),
        )
        .await
        .unwrap();
    let sleeper = if cfg!(windows) {
        "timeout /t 120 /nobreak > nul"
    } else {
        "sleep 120"
    };
    let _: Value = c
        .call(
            "runConfig.save",
            &json!({"appID": app["id"], "kind": "dev", "body": {"commands": [{"command": sleeper}]}}),
        )
        .await
        .unwrap();
    let started: Value = c
        .call("runner.run", &json!({"appID": app["id"]}))
        .await
        .unwrap();
    assert_eq!(started["running"], json!(true), "{started}");

    let _: Value = c.call("server.stop", &json!({})).await.unwrap();
    // Stopping the runner kills the process tree first, so allow a little more.
    let took = tokio::task::spawn_blocking(move || wait_exit(&mut child, Duration::from_secs(5)))
        .await
        .unwrap();
    eprintln!("exited {took:?} after server.stop with a running app");
    assert_released(data.path());
}
