//! `wm_wait` (port of `mcp/tools_wait.go`): waits for a run's URLs or
//! completion over the daemon's runner events, without reading logs.

use std::collections::HashSet;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::Notify;
use wm_api::types::StatusEvent;
use wm_api::{EVENT_RUNNER, Error, Event, SubscribeInput, errf, methods};
use wm_rpc::Client;

use super::{APP_REF_DESC, Output, Tool, go_escape, schema, str_prop};
use crate::daemon::*;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct WaitOptions {
    #[serde(rename = "sessionId")]
    pub session_id: String,
    /// `None` selects every command; `Some(vec![])` is refused.
    #[serde(rename = "commandIds")]
    pub command_ids: Option<Vec<i64>>,
    pub until: String,
    pub readiness: String,
    #[serde(rename = "timeoutSeconds")]
    pub timeout_seconds: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WaitUrl {
    #[serde(rename = "commandId")]
    pub command_id: i64,
    pub label: String,
    pub url: String,
}

/// Serialized in field order, as Go's struct is. `urls` is `null` until a
/// status was evaluated.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct WaitResult {
    pub reason: String,
    pub urls: Option<Vec<WaitUrl>>,
    pub status: StatusEvent,
}

impl WaitResult {
    /// The attributed URLs (empty before the first evaluation).
    #[cfg(test)]
    pub fn urls(&self) -> &[WaitUrl] {
        self.urls.as_deref().unwrap_or(&[])
    }
}

pub fn tool() -> Tool {
    Tool {
        name: "wm_wait",
        structured: true,
        description: "Wait for the current run's URLs or process completion without reading logs. Tracks all app commands by default, or selected commandIds. Default readiness=all waits for every selected command to have a URL or exit successfully, with at least one live URL; readiness=any returns on the first live URL. Any selected process failure returns failed. until=exit waits for completion. Returns attributed URLs and the full runner status. Idle output alone is not URL readiness. Does not start, stop or open the app.".into(),
        schema: schema(
            "Wait for a run",
            json!({
                "app": str_prop(APP_REF_DESC),
                "sessionId": str_prop("sessionId returned by wm_run; omit to bind to the current run. A replaced session is refused."),
                "commandIds": {"type": "array", "minItems": 1, "uniqueItems": true, "items": {"type": "integer", "minimum": 1}, "description": "Wait for these command processes only; omit for every command of the app. Other processes remain running."},
                "until": {"type": "string", "enum": ["ready", "exit"], "description": "ready (default): wait for URLs or exit; exit: wait for selected commands to finish"},
                "readiness": {"type": "string", "enum": ["all", "any"], "description": "all (default): every selected command must be ready or successfully finished; any: one live URL suffices. Select only web commands when workers have no URLs."},
                "timeoutSeconds": {"type": "integer", "minimum": 1, "maximum": 60, "description": "Maximum wait, default 30 seconds, max 60. Timeout returns status and never stops processes; call again with the same sessionId."},
            }),
            &[],
        ),
        handler: |link, args| Box::pin(handle(link, args)),
    }
}

async fn handle(link: DaemonLink, args: Args) -> Res<Output> {
    // Like Go's decode of a map: null scalars leave the default.
    let mut fields = args.clone();
    fields.retain(|_, v| !v.is_null());
    let mut options: WaitOptions = serde_json::from_value(Value::Object(fields))
        .map_err(|e| errf!(Invalid, "invalid wait parameters: {e}"))?;
    options.validate()?;
    let app = resolve_app(&link, arg_str(&args, "app")).await?;
    let client = link.dial().await?;
    let timeout = Duration::from_secs(options.timeout_seconds as u64);
    let result = wait_for_run(
        &ClientConn(client.clone()),
        app_id_of(&app),
        options,
        timeout,
    )
    .await;
    client.close();
    let result = result?;
    let text = serde_json::to_string_pretty(&result).unwrap_or_default();
    Ok(Output {
        value: serde_json::to_value(&result).unwrap_or(Value::Null),
        text: Some(go_escape(&text)),
    })
}

impl WaitOptions {
    /// Fills the defaults and refuses invalid selections.
    pub fn validate(&mut self) -> Res<()> {
        if self.until.is_empty() {
            self.until = "ready".into();
        }
        if self.readiness.is_empty() {
            self.readiness = "all".into();
        }
        if self.timeout_seconds == 0 {
            self.timeout_seconds = 30;
        }
        if self.until != "ready" && self.until != "exit" {
            return Err(errf!(Invalid, "until must be ready or exit"));
        }
        if self.readiness != "all" && self.readiness != "any" {
            return Err(errf!(Invalid, "readiness must be all or any"));
        }
        if !(1..=60).contains(&self.timeout_seconds) {
            return Err(errf!(Invalid, "timeoutSeconds must be 1..60"));
        }
        if let Some(ids) = &self.command_ids {
            if ids.is_empty() {
                return Err(errf!(Invalid, "commandIds must not be empty"));
            }
            let mut seen = HashSet::new();
            for &id in ids {
                if id <= 0 || !seen.insert(id) {
                    return Err(errf!(Invalid, "commandIds must be unique positive ids"));
                }
            }
        }
        Ok(())
    }
}

/// The connection a wait runs on (a dedicated one, closed afterwards), so a
/// test can stand in a fake.
pub trait WaitConn {
    fn status(&self, app_id: i64) -> impl Future<Output = Result<StatusEvent, Error>> + Send;
    fn subscribe(
        &self,
        filter: SubscribeInput,
        handler: Arc<dyn Fn(Event) + Send + Sync>,
    ) -> impl Future<Output = Result<(), Error>> + Send;
    /// Resolves when the connection to the daemon ends.
    fn closed(&self) -> impl Future<Output = ()> + Send;
}

struct ClientConn(Client);

impl WaitConn for ClientConn {
    async fn status(&self, app_id: i64) -> Result<StatusEvent, Error> {
        Ok(self
            .0
            .call::<StatusEvent, _>(methods::RUNNER_STATUS, &json!({"appID": app_id}))
            .await?)
    }

    async fn subscribe(
        &self,
        filter: SubscribeInput,
        handler: Arc<dyn Fn(Event) + Send + Sync>,
    ) -> Result<(), Error> {
        let mut sub = self.0.subscribe(&filter).await?;
        tokio::spawn(async move {
            while let Some(ev) = sub.recv().await {
                handler(ev);
            }
        });
        Ok(())
    }

    async fn closed(&self) {
        self.0.closed().await;
    }
}

/// Waits until `evaluate_wait` gives a reason, the connection drops, or
/// `timeout` passes (reason `timeout`, with the latest status).
pub async fn wait_for_run<C: WaitConn>(
    conn: &C,
    app_id: i64,
    options: WaitOptions,
    timeout: Duration,
) -> Result<WaitResult, Error> {
    let mut last = WaitResult::default();
    // Dropping the loop at the deadline also abandons a stalled status call.
    match tokio::time::timeout(timeout, wait_loop(conn, app_id, options, &mut last)).await {
        Ok(result) => result,
        Err(_) => {
            last.reason = "timeout".into();
            Ok(last)
        }
    }
}

async fn wait_loop<C: WaitConn>(
    conn: &C,
    app_id: i64,
    mut options: WaitOptions,
    last: &mut WaitResult,
) -> Result<WaitResult, Error> {
    let wake = Arc::new(Notify::new());
    // Subscribe before reading status so a fast exit/readiness cannot fall in a gap.
    let handler: Arc<dyn Fn(Event) + Send + Sync> = {
        let wake = wake.clone();
        Arc::new(move |ev: Event| {
            if ev.kind != EVENT_RUNNER || ev.app != app_id {
                return;
            }
            if ev.data.get("type").and_then(Value::as_str) == Some("status") {
                wake.notify_one();
            }
        })
    };
    let filter = SubscribeInput {
        types: vec![EVENT_RUNNER.to_string()],
        apps: vec![app_id],
    };
    conn.subscribe(filter, handler).await?;
    // Re-read current status on notifications rather than trusting queued,
    // possibly stale status events. A slow fallback covers dropped events.
    loop {
        let status = conn.status(app_id).await?;
        if status.session_id.is_empty() {
            return Err(errf!(NotFound, "app has no current run"));
        }
        if options.session_id.is_empty() {
            options.session_id = status.session_id.clone();
        }
        if options.session_id != status.session_id {
            return Err(errf!(
                Conflict,
                "run was replaced; start a new wait with the new sessionId"
            ));
        }
        *last = evaluate_wait(status, &options)?;
        if !last.reason.is_empty() {
            return Ok(last.clone());
        }
        tokio::select! {
            _ = conn.closed() => {
                return Err(errf!(Unavailable, "connection to daemon closed while waiting"));
            }
            _ = wake.notified() => {}
            _ = tokio::time::sleep(Duration::from_secs(1)) => {}
        }
    }
}

/// Decides whether a status satisfies the wait; an empty `reason` means keep
/// waiting.
pub fn evaluate_wait(status: StatusEvent, o: &WaitOptions) -> Result<WaitResult, Error> {
    let mut urls = Vec::new();
    let ids = o.command_ids.as_deref().unwrap_or(&[]);
    let mut selected: HashSet<i64> = ids.iter().copied().collect();
    let filtered = !ids.is_empty();
    let (mut count, mut finished, mut ready) = (0, 0, 0);
    let (mut killed, mut failed) = (false, false);
    for process in &status.processes {
        if filtered && !selected.contains(&process.command_id) {
            continue;
        }
        selected.remove(&process.command_id);
        count += 1;
        match process.status.as_str() {
            "error" => failed = true,
            "killed" => {
                finished += 1;
                killed = true;
            }
            "exited" => {
                finished += 1;
                if process.exit_code != Some(0) {
                    failed = true;
                }
            }
            _ => {}
        }
        if status.running && process.status == "running" && !process.urls.is_empty() {
            ready += 1;
            for url in &process.urls {
                urls.push(WaitUrl {
                    command_id: process.command_id,
                    label: process.label.clone(),
                    url: url.clone(),
                });
            }
        }
    }
    let mut out = WaitResult {
        reason: String::new(),
        urls: Some(urls),
        status,
    };
    if !selected.is_empty() {
        return Err(errf!(
            NotFound,
            "one or more commandIds are not in this run"
        ));
    }
    let status = &out.status;
    let reason = if failed || (!status.error.is_empty() && !filtered) {
        "failed"
    } else if killed {
        "stopped"
    } else if count > 0 && finished == count && (!ids.is_empty() || !status.running) {
        "completed"
    } else if !status.error.is_empty() && (ids.is_empty() || !status.running) {
        "failed"
    } else if !status.running {
        "stopped"
    } else if o.until == "ready" && ready > 0 && (o.readiness == "any" || ready + finished == count)
    {
        "ready"
    } else {
        ""
    };
    out.reason = reason.into();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::time::Instant;

    use tokio::sync::watch;
    use wm_api::Kind;
    use wm_api::types::ProcessState;

    use super::*;

    fn process(id: i64, state: &str, urls: &[&str]) -> ProcessState {
        ProcessState {
            command_id: id,
            label: "command".into(),
            status: state.into(),
            exit_code: (state == "exited").then_some(0),
            urls: urls.iter().map(|u| u.to_string()).collect(),
            ..Default::default()
        }
    }

    fn validated(mut o: WaitOptions) -> WaitOptions {
        o.validate().unwrap();
        o
    }

    /// Port of `TestWaitMultipleProcesses`.
    #[test]
    fn multiple_processes() {
        let a = "http://localhost:3000";
        let b = "http://localhost:4000";
        struct Case {
            name: &'static str,
            processes: Vec<ProcessState>,
            running: bool,
            options: WaitOptions,
            reason: &'static str,
            urls: usize,
        }
        let case = |name, processes, running, options, reason, urls| Case {
            name,
            processes,
            running,
            options,
            reason,
            urls,
        };
        let ids = |ids: &[i64]| WaitOptions {
            command_ids: Some(ids.to_vec()),
            ..Default::default()
        };
        let until_exit = WaitOptions {
            until: "exit".into(),
            ..Default::default()
        };
        let cases = vec![
            case(
                "wait for second URL",
                vec![process(1, "running", &[a]), process(2, "running", &[])],
                true,
                WaitOptions::default(),
                "",
                1,
            ),
            case(
                "all ready",
                vec![process(1, "running", &[a]), process(2, "running", &[b])],
                true,
                WaitOptions::default(),
                "ready",
                2,
            ),
            case(
                "any ready",
                vec![process(1, "running", &[a]), process(2, "pending", &[])],
                true,
                WaitOptions {
                    readiness: "any".into(),
                    ..Default::default()
                },
                "ready",
                1,
            ),
            case(
                "failure beats URL",
                vec![process(1, "running", &[a]), process(2, "error", &[])],
                true,
                WaitOptions::default(),
                "failed",
                1,
            ),
            case(
                "finished setup then serving",
                vec![process(1, "exited", &[]), process(2, "running", &[b])],
                true,
                WaitOptions::default(),
                "ready",
                1,
            ),
            case(
                "pending prevents readiness",
                vec![process(1, "running", &[a]), process(2, "pending", &[])],
                true,
                WaitOptions::default(),
                "",
                1,
            ),
            case(
                "selected ready ignores other failure",
                vec![process(1, "running", &[a]), process(2, "error", &[])],
                true,
                ids(&[1]),
                "ready",
                1,
            ),
            case(
                "selected done while others run",
                vec![process(1, "exited", &[]), process(2, "running", &[b])],
                true,
                WaitOptions {
                    command_ids: Some(vec![1]),
                    until: "exit".into(),
                    ..Default::default()
                },
                "completed",
                0,
            ),
            case(
                "subset excludes later URL",
                vec![process(1, "running", &[]), process(2, "running", &[b])],
                true,
                ids(&[1]),
                "",
                0,
            ),
            case(
                "exit waits past ready",
                vec![process(1, "running", &[a]), process(2, "running", &[b])],
                true,
                until_exit.clone(),
                "",
                2,
            ),
            case(
                "one exit is not all done",
                vec![process(1, "exited", &[]), process(2, "running", &[])],
                true,
                until_exit.clone(),
                "",
                0,
            ),
            case(
                "all done",
                vec![process(1, "exited", &[]), process(2, "exited", &[])],
                false,
                until_exit,
                "completed",
                0,
            ),
            case(
                "ignore stale URL",
                vec![process(1, "exited", &[a])],
                false,
                WaitOptions::default(),
                "completed",
                0,
            ),
            case(
                "intentional stop",
                vec![process(1, "killed", &[]), process(2, "pending", &[])],
                false,
                WaitOptions::default(),
                "stopped",
                0,
            ),
        ];
        for c in cases {
            let status = StatusEvent {
                app_id: 1,
                session_id: "run".into(),
                running: c.running,
                processes: c.processes,
                ..Default::default()
            };
            let result = evaluate_wait(status, &validated(c.options)).unwrap();
            assert_eq!(result.reason, c.reason, "{}", c.name);
            assert_eq!(result.urls().len(), c.urls, "{}", c.name);
            for url in result.urls() {
                assert!(
                    url.command_id != 0 && !url.label.is_empty(),
                    "{}: URL lost process attribution",
                    c.name
                );
            }
        }
    }

    /// Port of `TestWaitValidationAndStartupFailure`.
    #[test]
    fn validation_and_startup_failure() {
        let bad = [
            WaitOptions {
                timeout_seconds: -1,
                ..Default::default()
            },
            WaitOptions {
                timeout_seconds: 61,
                ..Default::default()
            },
            WaitOptions {
                until: "invalid".into(),
                ..Default::default()
            },
            WaitOptions {
                readiness: "invalid".into(),
                ..Default::default()
            },
            WaitOptions {
                command_ids: Some(vec![]),
                ..Default::default()
            },
            WaitOptions {
                command_ids: Some(vec![0]),
                ..Default::default()
            },
            WaitOptions {
                command_ids: Some(vec![1, 1]),
                ..Default::default()
            },
        ];
        for mut o in bad {
            assert!(o.validate().is_err(), "accepted {o:?}");
        }
        let o = validated(WaitOptions {
            command_ids: Some(vec![99]),
            ..Default::default()
        });
        let status = StatusEvent {
            processes: vec![process(1, "running", &[])],
            ..Default::default()
        };
        assert_eq!(
            evaluate_wait(status, &o).unwrap_err().kind,
            Kind::NotFound,
            "unknown command was accepted"
        );
        let o = validated(WaitOptions::default());
        let status = StatusEvent {
            error: "template failure".into(),
            processes: vec![process(1, "pending", &[])],
            ..Default::default()
        };
        assert_eq!(evaluate_wait(status, &o).unwrap().reason, "failed");
        let status = StatusEvent {
            error: "template restore failure".into(),
            processes: vec![process(1, "exited", &[])],
            ..Default::default()
        };
        assert_eq!(evaluate_wait(status, &o).unwrap().reason, "failed");
    }

    struct FakeInner {
        status: StatusEvent,
        handler: Option<Arc<dyn Fn(Event) + Send + Sync>>,
        filter: SubscribeInput,
        reads: usize,
    }

    struct Fake {
        inner: Mutex<FakeInner>,
        closed: watch::Sender<bool>,
    }

    impl Fake {
        fn new(status: StatusEvent) -> Self {
            Fake {
                inner: Mutex::new(FakeInner {
                    status,
                    handler: None,
                    filter: SubscribeInput::default(),
                    reads: 0,
                }),
                closed: watch::channel(false).0,
            }
        }
        fn close(&self) {
            self.closed.send_replace(true);
        }
    }

    impl WaitConn for Fake {
        async fn status(&self, _app_id: i64) -> Result<StatusEvent, Error> {
            if *self.closed.borrow() {
                return Err(Error::failed("closed"));
            }
            let mut inner = self.inner.lock().unwrap();
            inner.reads += 1;
            Ok(inner.status.clone())
        }
        async fn subscribe(
            &self,
            filter: SubscribeInput,
            handler: Arc<dyn Fn(Event) + Send + Sync>,
        ) -> Result<(), Error> {
            let mut inner = self.inner.lock().unwrap();
            inner.filter = filter;
            inner.handler = Some(handler);
            Ok(())
        }
        async fn closed(&self) {
            let mut rx = self.closed.subscribe();
            let _ = rx.wait_for(|c| *c).await;
        }
    }

    /// Port of `TestWaitEventsTimeoutAndReplacement`.
    #[tokio::test]
    async fn events_timeout_and_replacement() {
        for reason in ["ready", "completed", "timeout", "replaced", "disconnected"] {
            let fake = Arc::new(Fake::new(StatusEvent {
                app_id: 1,
                session_id: "first".into(),
                running: true,
                processes: vec![process(1, "running", &[]), process(2, "running", &[])],
                ..Default::default()
            }));
            let options = validated(WaitOptions::default());
            let timeout = if reason == "timeout" {
                Duration::from_millis(300)
            } else {
                Duration::from_secs(5)
            };
            let task = {
                let fake = fake.clone();
                tokio::spawn(async move { wait_for_run(&*fake, 1, options, timeout).await })
            };
            // Wait until the initial snapshot has been read before changing state.
            let deadline = Instant::now() + Duration::from_secs(1);
            while fake.inner.lock().unwrap().reads == 0 {
                assert!(Instant::now() < deadline, "wait never subscribed");
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
            let handler = {
                let mut inner = fake.inner.lock().unwrap();
                assert_eq!(
                    inner.filter.apps,
                    vec![1],
                    "subscription is not scoped to app"
                );
                match reason {
                    "ready" => {
                        inner.status.processes = vec![
                            process(1, "running", &["http://localhost:3000"]),
                            process(2, "running", &["http://localhost:4000"]),
                        ]
                    }
                    "completed" => {
                        inner.status.running = false;
                        inner.status.processes =
                            vec![process(1, "exited", &[]), process(2, "exited", &[])];
                    }
                    "replaced" => inner.status.session_id = "second".into(),
                    _ => {}
                }
                inner.handler.clone().unwrap()
            };
            match reason {
                "timeout" => {}
                "disconnected" => fake.close(),
                _ => handler(Event {
                    kind: EVENT_RUNNER.into(),
                    app: 1,
                    data: json!({"type": "status"}),
                }),
            }
            let result = tokio::time::timeout(Duration::from_secs(3), task)
                .await
                .unwrap_or_else(|_| panic!("{reason}: wait did not return"))
                .unwrap();
            match reason {
                "replaced" => assert_eq!(result.unwrap_err().kind, Kind::Conflict, "replacement"),
                "disconnected" => {
                    assert_eq!(result.unwrap_err().kind, Kind::Unavailable, "disconnect")
                }
                _ => {
                    let result = result.unwrap_or_else(|e| panic!("{reason}: {e}"));
                    assert_eq!(result.reason, reason);
                }
            }
        }
    }
}
