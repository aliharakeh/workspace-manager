//! `Link`: the GUI's connection to the daemon (port of `gui/link.go`).
//!
//! A dedicated thread runs a small tokio runtime that owns one
//! [`wm_rpc::Client`] of kind `gui`. It dials (starting the daemon on demand;
//! `WM_DAEMON` overrides the executable), subscribes to every event, and after
//! a lost connection dials again and resubscribes. Daemon events and
//! connection changes are forwarded as [`LinkEvent`]s over a channel the GPUI
//! side drains. [`Link::call`] can be awaited from any executor, GPUI's
//! included.

use std::sync::Arc;
use std::time::Duration;

use futures::channel::mpsc;
use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::runtime::Handle;
use tokio::sync::watch;
use wm_api::types::{BlueprintLogEvent, LogEvent, StatusEvent};
use wm_api::{
    DataChanged, EVENT_BLUEPRINT, EVENT_DATA_CHANGED, EVENT_RUNNER, Event, SubscribeInput,
};
use wm_rpc::{Client, Options};

/// What the link tells the UI.
// Events go one at a time through a channel; boxing the daemon event would
// save nothing worth an allocation per event.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub enum LinkEvent {
    /// Connected (or reconnected): the UI must reload its lists and any open
    /// terminal.
    Connected,
    /// The connection was lost; the link keeps redialing.
    Disconnected,
    /// A pushed daemon event.
    Daemon(UiEvent),
}

/// A daemon event the UI cares about, decoded.
#[derive(Debug, Clone, PartialEq)]
pub enum UiEvent {
    Log(LogEvent),
    Status(StatusEvent),
    DataChanged(DataChanged),
    /// A blueprint run's log or failure prompt.
    Blueprint(BlueprintLogEvent),
    /// Anything else the UI does not know.
    Other(String),
}

/// Decodes a pushed [`Event`] (`runnerEvent` carries `{type: "log"|"status"}`).
pub fn map_event(ev: Event) -> UiEvent {
    match ev.kind.as_str() {
        EVENT_RUNNER => {
            let tag = ev.data.get("type").and_then(|t| t.as_str()).unwrap_or("");
            match tag {
                "log" => match serde_json::from_value::<LogEvent>(ev.data) {
                    Ok(mut l) => {
                        if l.app_id == 0 {
                            l.app_id = ev.app;
                        }
                        UiEvent::Log(l)
                    }
                    Err(_) => UiEvent::Other(ev.kind),
                },
                "status" => match serde_json::from_value::<StatusEvent>(ev.data) {
                    Ok(mut s) => {
                        if s.app_id == 0 {
                            s.app_id = ev.app;
                        }
                        UiEvent::Status(s)
                    }
                    Err(_) => UiEvent::Other(ev.kind),
                },
                _ => UiEvent::Other(ev.kind),
            }
        }
        EVENT_DATA_CHANGED => match serde_json::from_value::<DataChanged>(ev.data) {
            Ok(d) => UiEvent::DataChanged(d),
            Err(_) => UiEvent::Other(ev.kind),
        },
        EVENT_BLUEPRINT => match serde_json::from_value::<BlueprintLogEvent>(ev.data) {
            Ok(b) => UiEvent::Blueprint(b),
            Err(_) => UiEvent::Other(ev.kind),
        },
        _ => UiEvent::Other(ev.kind),
    }
}

/// A scripted daemon for tests: answers every call immediately.
pub type FakeHandler =
    dyn Fn(&str, serde_json::Value) -> anyhow::Result<serde_json::Value> + Send + Sync;

/// Handle to the connection; cheap to clone.
#[derive(Clone)]
pub struct Link {
    inner: Inner,
}

#[derive(Clone)]
enum Inner {
    Live {
        handle: Handle,
        client: watch::Receiver<Option<Client>>,
    },
    /// Test double (see [`Link::fake`]).
    Fake(Arc<FakeHandler>),
}

/// How long a call waits for the daemon to come up before failing.
const CALL_WAIT: Duration = Duration::from_secs(20);

impl Link {
    /// Starts the background runtime and the connect loop.
    pub fn start() -> (Link, mpsc::UnboundedReceiver<LinkEvent>) {
        let (ev_tx, ev_rx) = mpsc::unbounded();
        let (client_tx, client_rx) = watch::channel(None);
        let (handle_tx, handle_rx) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("wm-link".into())
            .spawn(move || {
                let rt = tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .enable_all()
                    .build()
                    .expect("tokio runtime");
                let _ = handle_tx.send(rt.handle().clone());
                rt.block_on(supervise(ev_tx, client_tx));
            })
            .expect("spawn link thread");
        let handle = handle_rx.recv().expect("link runtime handle");
        (
            Link {
                inner: Inner::Live {
                    handle,
                    client: client_rx,
                },
            },
            ev_rx,
        )
    }

    /// A link that never touches a daemon: `handler` answers each call
    /// synchronously. For tests of the stores and views.
    pub fn fake(
        handler: impl Fn(&str, serde_json::Value) -> anyhow::Result<serde_json::Value>
        + Send
        + Sync
        + 'static,
    ) -> Link {
        Link {
            inner: Inner::Fake(Arc::new(handler)),
        }
    }

    /// Calls a daemon method. Waits (up to 20 s) for a connection first, so a
    /// call made while the daemon is starting does not fail needlessly.
    pub async fn call<R, P>(&self, method: &'static str, params: P) -> anyhow::Result<R>
    where
        R: DeserializeOwned + Send + 'static,
        P: Serialize + Send + Sync + 'static,
    {
        let (handle, client) = match &self.inner {
            Inner::Live { handle, client } => (handle, client),
            Inner::Fake(f) => {
                let value = serde_json::to_value(&params)?;
                let out = f(method, value)?;
                return Ok(serde_json::from_value(out)?);
            }
        };
        let mut rx = client.clone();
        let task = handle.spawn(async move {
            let client = tokio::time::timeout(CALL_WAIT, async {
                loop {
                    let current = rx.borrow().clone();
                    if let Some(c) = current {
                        return Some(c);
                    }
                    if rx.changed().await.is_err() {
                        return None;
                    }
                }
            })
            .await
            .ok()
            .flatten()
            .ok_or_else(|| anyhow::anyhow!("not connected to the daemon"))?;
            client
                .call::<R, P>(method, &params)
                .await
                .map_err(anyhow::Error::from)
        });
        task.await
            .map_err(|e| anyhow::anyhow!("link task failed: {e}"))?
    }

    /// Whether a connection is currently up.
    pub fn connected(&self) -> bool {
        match &self.inner {
            Inner::Live { client, .. } => client.borrow().is_some(),
            Inner::Fake(_) => true,
        }
    }
}

/// Whether a daemon reporting `version` is another build than this GUI.
fn is_stale(version: &str) -> bool {
    !version.is_empty() && version != wm_api::VERSION
}

async fn supervise(
    ev_tx: mpsc::UnboundedSender<LinkEvent>,
    client_tx: watch::Sender<Option<Client>>,
) {
    let mut delay = Duration::from_millis(250);
    // A daemon of another build is stopped once; the next dial starts this
    // executable's daemon. Never in a loop: a `WM_DAEMON` override may
    // legitimately report another version.
    let mut stopped_stale = false;
    loop {
        if ev_tx.is_closed() {
            return;
        }
        let opts = Options {
            kind: wm_api::CLIENT_GUI.to_string(),
            name: "wm-gui".into(),
            version: wm_api::VERSION.to_string(),
            start: Some(wm_rpc::start_daemon()),
            ..Default::default()
        };
        let client = match Client::dial(opts).await {
            Ok(c) => c,
            Err(e) => {
                tracing::warn!("dialing the daemon: {e}");
                tokio::time::sleep(delay).await;
                delay = (delay * 2).min(Duration::from_secs(5));
                continue;
            }
        };
        if !stopped_stale && is_stale(&client.info().version) {
            stopped_stale = true;
            tracing::info!(
                "daemon version {:?} differs from {:?}: stopping it",
                client.info().version,
                wm_api::VERSION
            );
            let _: Result<serde_json::Value, _> = client
                .call(wm_api::methods::STOP, &serde_json::json!({}))
                .await;
            client.close();
            tokio::time::sleep(Duration::from_millis(500)).await;
            continue;
        }
        let mut sub = match client.subscribe(&SubscribeInput::default()).await {
            Ok(s) => s,
            Err(e) => {
                tracing::warn!("subscribing: {e}");
                client.close();
                tokio::time::sleep(delay).await;
                continue;
            }
        };
        delay = Duration::from_millis(250);
        let _ = client_tx.send(Some(client));
        if ev_tx.unbounded_send(LinkEvent::Connected).is_err() {
            return;
        }
        while let Some(ev) = sub.recv().await {
            if ev_tx
                .unbounded_send(LinkEvent::Daemon(map_event(ev)))
                .is_err()
            {
                return;
            }
        }
        let _ = client_tx.send(None);
        if ev_tx.unbounded_send(LinkEvent::Disconnected).is_err() {
            return;
        }
        tokio::time::sleep(delay).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn runner(app: i64, data: serde_json::Value) -> Event {
        Event {
            kind: EVENT_RUNNER.into(),
            app,
            data,
        }
    }

    #[test]
    fn stale_daemon_detection() {
        assert!(!is_stale(wm_api::VERSION));
        assert!(!is_stale(""));
        assert!(is_stale("0.0.0-other"));
    }

    #[test]
    fn maps_log_event() {
        let ev = runner(
            7,
            json!({"type":"log","commandId":3,"offset":10,"data":"aGk=","ts":1}),
        );
        match map_event(ev) {
            UiEvent::Log(l) => {
                assert_eq!(l.app_id, 7, "app id falls back to the envelope");
                assert_eq!((l.command_id, l.offset, l.data.as_str()), (3, 10, "aGk="));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn maps_status_and_data_changed() {
        let st = runner(
            2,
            json!({"type":"status","sessionId":"s1","appId":2,"running":true,"processes":null}),
        );
        match map_event(st) {
            UiEvent::Status(s) => assert!(s.running && s.session_id == "s1"),
            other => panic!("{other:?}"),
        }
        let dc = Event {
            kind: EVENT_DATA_CHANGED.into(),
            app: 0,
            data: json!({"entity":"app","ids":null}),
        };
        assert_eq!(
            map_event(dc),
            UiEvent::DataChanged(DataChanged {
                entity: "app".into(),
                ids: vec![]
            })
        );
    }

    #[test]
    fn blueprint_events_are_decoded_and_unknown_are_other() {
        let ev = Event {
            kind: "blueprintEvent".into(),
            app: 0,
            data: json!({"runId":"r1","stream":"data","text":"","data":"aGk=","ts":2}),
        };
        match map_event(ev) {
            UiEvent::Blueprint(b) => {
                assert_eq!((b.run_id.as_str(), b.stream.as_str()), ("r1", "data"))
            }
            other => panic!("{other:?}"),
        }
        let ev = Event {
            kind: "whatever".into(),
            app: 0,
            data: json!({}),
        };
        assert_eq!(map_event(ev), UiEvent::Other("whatever".into()));
        assert!(matches!(
            map_event(runner(1, json!({"type":"weird"}))),
            UiEvent::Other(_)
        ));
    }
}
