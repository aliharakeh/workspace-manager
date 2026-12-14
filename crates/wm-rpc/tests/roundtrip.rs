//! In-process server + client tests over AF_UNIX and loopback TCP.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::Notify;
use wm_api::{Error, Event, Kind, ServerInfo, SubscribeInput, methods};
use wm_rpc::transport::{Stream, connect_tcp, connect_unix};
use wm_rpc::{
    CODE_DOMAIN, CODE_METHOD_UNKNOWN, CancellationToken, Client, Conn, Options, RpcError, Server,
    Transport, default_hello, handler, listen_local, listen_tcp, permit_by_registry,
    publish_endpoint, typed,
};

struct Fixture {
    server: Server,
    dir: tempfile::TempDir,
    socket: PathBuf,
    tcp_addr: String,
    token: String,
    cancel: CancellationToken,
}

async fn fixture() -> Fixture {
    let dir = tempfile::Builder::new().prefix("wm").tempdir().unwrap();
    let socket = dir.path().join("wmd.sock");
    let server = Server::new(
        default_hello(|| ServerInfo {
            version: "test".into(),
            ..Default::default()
        }),
        Some(permit_by_registry()),
    );

    // Pair of methods that can only both finish if requests run concurrently.
    let gate = Arc::new(Notify::new());
    let g = gate.clone();
    server.register(
        methods::APPS_LIST,
        handler(move |_, _| {
            let g = g.clone();
            async move {
                tokio::time::timeout(Duration::from_secs(5), g.notified())
                    .await
                    .map_err(|_| Error::failed("never released"))?;
                Ok(json!("released"))
            }
        }),
    );
    let g = gate.clone();
    server.register(
        methods::APPS_CREATE,
        handler(move |_, _| {
            let g = g.clone();
            async move {
                g.notify_one();
                Ok(json!("opened"))
            }
        }),
    );
    server.register(
        methods::WORKSPACES_LIST,
        handler(|_, _| async { Ok(json!([])) }),
    );
    // Echoes the caller's kind.
    server.register(
        methods::APPS_GET,
        handler(|ctx, _| async move { Ok(json!(ctx.kind)) }),
    );
    // GUI-only method.
    server.register(
        methods::SETTINGS_GET,
        handler(|_, _| async { Ok(json!({"theme": "dark"})) }),
    );
    // Typed handler with an error depending on params.
    #[derive(serde::Deserialize, Default)]
    struct Fail {
        kind: String,
    }
    server.register(
        methods::APPS_DELETE,
        typed(|_, p: Fail| async move {
            Err::<(), _>(Error::new(Kind::parse(&p.kind), format!("boom {}", p.kind)))
        }),
    );
    server.register(
        methods::APPS_UPDATE,
        handler(|_, _| async { panic!("handler bug") }),
    );

    let cancel = CancellationToken::new();
    let l = listen_local(&socket).unwrap();
    tokio::spawn({
        let (s, c) = (server.clone(), cancel.clone());
        async move { s.serve(l, c).await }
    });
    let (tl, ep) = listen_tcp().await.unwrap();
    publish_endpoint(&dir.path().join("wmd.endpoint"), &ep.clone().into()).unwrap();
    tokio::spawn({
        let (s, c, t) = (server.clone(), cancel.clone(), ep.token.clone());
        async move { s.serve_token(tl, t, c).await }
    });
    Fixture {
        server,
        socket,
        tcp_addr: ep.addr,
        token: ep.token,
        dir,
        cancel,
    }
}

fn opts(f: &Fixture, kind: &str, transport: Transport) -> Options {
    Options {
        kind: kind.into(),
        version: "test".into(),
        socket: Some(f.socket.clone()),
        transport,
        ..Default::default()
    }
}

fn server_err(r: Result<Value, RpcError>) -> (i64, String, Kind) {
    match r {
        Err(RpcError::Server {
            code,
            message,
            kind,
        }) => (code, message, kind),
        other => panic!("expected a server error, got {other:?}"),
    }
}

async fn each_transport() -> (Fixture, Vec<(&'static str, Client)>) {
    let f = fixture().await;
    let unix = Client::dial(opts(&f, "gui", Transport::Unix))
        .await
        .unwrap();
    let tcp = Client::dial(opts(&f, "gui", Transport::Tcp)).await.unwrap();
    (f, vec![("unix", unix), ("tcp", tcp)])
}

#[tokio::test]
async fn hello_and_call_over_both_transports() {
    let (f, clients) = each_transport().await;
    for (name, c) in &clients {
        assert_eq!(c.info().version, "test", "{name}");
        let v: Value = c.call(methods::WORKSPACES_LIST, &()).await.unwrap();
        assert_eq!(v, json!([]), "{name}");
    }
    assert_eq!(f.server.client_count(), 2);
    drop(clients);
}

#[tokio::test]
async fn hello_gate_refuses_everything_before_hello() {
    let f = fixture().await;
    for stream in [
        connect_unix(&f.socket).await.unwrap(),
        // TCP with a token still has to say hello first.
        connect_tcp(&f.tcp_addr).await.unwrap(),
    ] {
        let conn = Conn::new(stream);
        let (code, msg, kind) = server_err(conn.call_value(methods::WORKSPACES_LIST, &()).await);
        assert_eq!(code, CODE_DOMAIN);
        assert_eq!(kind, Kind::Unavailable);
        assert!(msg.contains("hello"), "{msg}");
        // Subscribe is gated too.
        let (_, _, kind) = server_err(
            conn.call_value(methods::SUBSCRIBE, &SubscribeInput::default())
                .await,
        );
        assert_eq!(kind, Kind::Unavailable);
    }
}

#[tokio::test]
async fn missing_kind_is_agent() {
    let f = fixture().await;
    let c = Client::dial(opts(&f, "", Transport::Unix)).await.unwrap();
    assert_eq!(c.kind(), "agent");
    let kind: String = c.call(methods::APPS_GET, &()).await.unwrap();
    assert_eq!(kind, "agent");

    // A raw hello with no kind at all is an agent as well.
    let conn = Conn::new(connect_unix(&f.socket).await.unwrap());
    conn.call_value(methods::HELLO, &json!({})).await.unwrap();
    let v = conn.call_value(methods::APPS_GET, &()).await.unwrap();
    assert_eq!(v, json!("agent"));
    // A null/absent hello params too.
    let conn = Conn::new(connect_unix(&f.socket).await.unwrap());
    conn.call_value(methods::HELLO, &()).await.unwrap();
    assert_eq!(
        conn.call_value(methods::APPS_GET, &()).await.unwrap(),
        json!("agent")
    );
}

#[tokio::test]
async fn agents_cannot_call_gui_only_methods() {
    let f = fixture().await;
    let agent = Client::dial(opts(&f, "agent", Transport::Unix))
        .await
        .unwrap();
    let (code, _, kind) = server_err(agent.call_value(methods::SETTINGS_GET, &()).await);
    assert_eq!((code, kind), (CODE_DOMAIN, Kind::Unavailable));
    let gui = Client::dial(opts(&f, "gui", Transport::Unix))
        .await
        .unwrap();
    let v = gui.call_value(methods::SETTINGS_GET, &()).await.unwrap();
    assert_eq!(v["theme"], "dark");
}

#[tokio::test]
async fn token_required_over_tcp_only() {
    let f = fixture().await;

    // No token, wrong token, non-string token: refused, and the connection
    // stays unauthenticated.
    for params in [
        json!({"kind": "gui"}),
        json!({"kind": "gui", "token": "nope"}),
        json!({"kind": "gui", "token": 7}),
        json!({"kind": "gui", "token": f.token.to_uppercase() + "x"}),
    ] {
        let conn = Conn::new(connect_tcp(&f.tcp_addr).await.unwrap());
        let (_, msg, kind) = server_err(conn.call_value(methods::HELLO, &params).await);
        assert_eq!(kind, Kind::Unavailable);
        assert!(msg.contains("token"), "{msg}");
        let (_, _, kind) = server_err(conn.call_value(methods::WORKSPACES_LIST, &()).await);
        assert_eq!(kind, Kind::Unavailable);
    }
    // Missing params entirely.
    let conn = Conn::new(connect_tcp(&f.tcp_addr).await.unwrap());
    let (_, _, kind) = server_err(conn.call_value(methods::HELLO, &()).await);
    assert_eq!(kind, Kind::Unavailable);

    // The right token works.
    let conn = Conn::new(connect_tcp(&f.tcp_addr).await.unwrap());
    conn.call_value(methods::HELLO, &json!({"kind": "gui", "token": f.token}))
        .await
        .unwrap();
    conn.call_value(methods::WORKSPACES_LIST, &())
        .await
        .unwrap();

    // The unix socket needs no token.
    let conn = Conn::new(connect_unix(&f.socket).await.unwrap());
    conn.call_value(methods::HELLO, &json!({"kind": "gui"}))
        .await
        .unwrap();
}

#[tokio::test]
async fn unknown_method_code() {
    let (_f, clients) = each_transport().await;
    for (_, c) in &clients {
        let (code, msg, kind) = server_err(c.call_value("no.such.method", &()).await);
        assert_eq!(code, CODE_METHOD_UNKNOWN);
        assert_eq!(code, -32601);
        assert!(msg.contains("no.such.method"));
        // The wire reply carries no kind, which reads as the default.
        assert_eq!(kind, Kind::Failed);
        // A known registry method without a handler is unknown as well.
        let (code, ..) = server_err(c.call_value(methods::NOTES_LIST, &()).await);
        assert_eq!(code, CODE_METHOD_UNKNOWN);
    }
}

#[tokio::test]
async fn error_kinds_roundtrip() {
    let (_f, clients) = each_transport().await;
    for (_, c) in &clients {
        for kind in [
            Kind::Invalid,
            Kind::NotFound,
            Kind::Conflict,
            Kind::Unavailable,
            Kind::Failed,
        ] {
            let (code, msg, got) = server_err(
                c.call_value(methods::APPS_DELETE, &json!({"kind": kind.as_str()}))
                    .await,
            );
            assert_eq!(code, CODE_DOMAIN);
            assert_eq!(got, kind);
            assert_eq!(msg, format!("boom {}", kind.as_str()));
        }
        // Bad params through a typed handler are `invalid`.
        let (_, msg, kind) = server_err(c.call_value(methods::APPS_DELETE, &json!([1])).await);
        assert_eq!(kind, Kind::Invalid);
        assert!(msg.starts_with("invalid parameters"));
        // And RpcError converts to a typed wm_api::Error.
        let e = c
            .call_value(methods::APPS_DELETE, &json!({"kind": "conflict"}))
            .await
            .unwrap_err();
        let e: Error = e.into();
        assert_eq!(e.kind, Kind::Conflict);
    }
}

#[tokio::test]
async fn requests_run_concurrently_on_one_connection() {
    let (_f, clients) = each_transport().await;
    for (_, c) in &clients {
        // apps.list blocks until apps.create runs; with sequential dispatch the
        // second call could never be read.
        let c2 = c.clone();
        let blocked = tokio::spawn(async move { c2.call_value(methods::APPS_LIST, &()).await });
        tokio::time::sleep(Duration::from_millis(100)).await;
        let opened = c.call_value(methods::APPS_CREATE, &()).await.unwrap();
        assert_eq!(opened, json!("opened"));
        assert_eq!(blocked.await.unwrap().unwrap(), json!("released"));
    }
}

#[tokio::test]
async fn many_parallel_calls_correlate_by_id() {
    let f = fixture().await;
    let c = Client::dial(opts(&f, "gui", Transport::Unix))
        .await
        .unwrap();
    let mut tasks = Vec::new();
    for _ in 0..50 {
        let c = c.clone();
        tasks.push(tokio::spawn(async move {
            let kind: String = c.call(methods::APPS_GET, &()).await.unwrap();
            kind
        }));
    }
    for t in tasks {
        assert_eq!(t.await.unwrap(), "gui");
    }
}

fn ev(kind: &str, app: i64) -> Event {
    Event {
        kind: kind.into(),
        app,
        data: json!({"n": app}),
    }
}

#[tokio::test]
async fn event_filtering() {
    let (f, clients) = each_transport().await;
    let mut subs = Vec::new();
    for (_, c) in &clients {
        // Only dataChanged events for app 1 (global events always match).
        let filter = SubscribeInput {
            types: vec![wm_api::EVENT_DATA_CHANGED.into()],
            apps: vec![1],
        };
        subs.push(c.subscribe(&filter).await.unwrap());
    }
    // A third client with an empty filter gets everything.
    let all = Client::dial(opts(&f, "agent", Transport::Unix))
        .await
        .unwrap();
    let mut all_sub = all.subscribe(&SubscribeInput::default()).await.unwrap();

    f.server.broadcast(&ev(wm_api::EVENT_RUNNER, 1)); // wrong type
    f.server.broadcast(&ev(wm_api::EVENT_DATA_CHANGED, 2)); // wrong app
    f.server.broadcast(&ev(wm_api::EVENT_DATA_CHANGED, 1)); // match
    f.server.broadcast(&ev(wm_api::EVENT_DATA_CHANGED, 0)); // global: match

    for sub in &mut subs {
        let a = tokio::time::timeout(Duration::from_secs(5), sub.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!((a.kind.as_str(), a.app), (wm_api::EVENT_DATA_CHANGED, 1));
        let b = sub.recv().await.unwrap();
        assert_eq!((b.kind.as_str(), b.app), (wm_api::EVENT_DATA_CHANGED, 0));
    }
    let mut got = Vec::new();
    for _ in 0..4 {
        let e = tokio::time::timeout(Duration::from_secs(5), all_sub.recv())
            .await
            .unwrap()
            .unwrap();
        got.push((e.kind, e.app));
    }
    assert_eq!(got[0], (wm_api::EVENT_RUNNER.to_string(), 1));
    assert_eq!(got[3], (wm_api::EVENT_DATA_CHANGED.to_string(), 0));
    // Nothing further queued for the filtered subscribers.
    for sub in &mut subs {
        assert!(
            tokio::time::timeout(Duration::from_millis(150), sub.recv())
                .await
                .is_err()
        );
    }
}

#[tokio::test]
async fn no_events_before_subscribe() {
    let f = fixture().await;
    // A raw connection listening for events but never subscribing.
    let quiet = Conn::new(connect_unix(&f.socket).await.unwrap());
    quiet
        .call_value(methods::HELLO, &json!({"kind": "agent"}))
        .await
        .unwrap();
    let mut quiet_rx = quiet.events();
    let sub = Client::dial(opts(&f, "gui", Transport::Unix))
        .await
        .unwrap();
    let mut sub_rx = sub.subscribe(&SubscribeInput::default()).await.unwrap();

    f.server.broadcast(&ev(wm_api::EVENT_RUNNER, 1));
    f.server.broadcast(&ev(wm_api::EVENT_DATA_CHANGED, 0));
    for want in [wm_api::EVENT_RUNNER, wm_api::EVENT_DATA_CHANGED] {
        let e = tokio::time::timeout(Duration::from_secs(5), sub_rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(e.kind, want);
    }
    // Round-trip a call so anything pushed earlier would have arrived.
    quiet.call_value(methods::APPS_GET, &()).await.unwrap();
    assert!(
        quiet_rx.try_recv().is_err(),
        "unsubscribed client got an event"
    );

    // Subscribing later starts the stream.
    quiet
        .call_value(methods::SUBSCRIBE, &SubscribeInput::default())
        .await
        .unwrap();
    f.server.broadcast(&ev(wm_api::EVENT_RUNNER, 2));
    let raw = tokio::time::timeout(Duration::from_secs(5), quiet_rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(raw.data["appId"], 2);
}

#[tokio::test]
async fn burst_of_events_arrives_in_order() {
    // Many queued lines are written in batches; order and framing must hold.
    let f = fixture().await;
    let c = Client::dial(opts(&f, "gui", Transport::Unix))
        .await
        .unwrap();
    let mut sub = c.subscribe(&SubscribeInput::default()).await.unwrap();
    let big = "x".repeat(70 * 1024);
    for i in 1..=200 {
        f.server.broadcast(&Event {
            kind: wm_api::EVENT_RUNNER.into(),
            app: i,
            data: json!({"s": big}),
        });
    }
    for i in 1..=200 {
        let e = tokio::time::timeout(Duration::from_secs(10), sub.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(e.app, i);
        assert_eq!(e.data["s"].as_str().unwrap().len(), big.len());
    }
}

#[tokio::test]
async fn events_have_the_wire_shape_clients_expect() {
    // {event, data} with data being the serialized api.Event.
    let f = fixture().await;
    let conn = Conn::new(connect_unix(&f.socket).await.unwrap());
    conn.call_value(methods::HELLO, &json!({"kind": "gui"}))
        .await
        .unwrap();
    let mut rx = conn.events();
    let ok = conn
        .call_value(methods::SUBSCRIBE, &json!({"types": null, "apps": null}))
        .await
        .unwrap();
    assert_eq!(ok, json!({"ok": true}));
    f.server.broadcast(&ev(wm_api::EVENT_RUNNER, 5));
    let raw = rx.recv().await.unwrap();
    assert_eq!(raw.event, "runnerEvent");
    assert_eq!(raw.data["type"], "runnerEvent");
    assert_eq!(raw.data["appId"], 5);
    assert_eq!(raw.data["data"], json!({"n": 5}));
}

#[tokio::test]
async fn invalid_subscribe_filter() {
    let f = fixture().await;
    let c = Client::dial(opts(&f, "gui", Transport::Unix))
        .await
        .unwrap();
    let (code, msg, kind) = server_err(
        c.call_value(methods::SUBSCRIBE, &json!({"types": "nope"}))
            .await,
    );
    assert_eq!((code, kind), (CODE_DOMAIN, Kind::Invalid));
    assert!(msg.starts_with("invalid subscribe filter"));
}

#[tokio::test]
async fn panicking_handler_fails_only_that_call() {
    let f = fixture().await;
    let c = Client::dial(opts(&f, "gui", Transport::Unix))
        .await
        .unwrap();
    let (code, ..) = server_err(c.call_value(methods::APPS_UPDATE, &()).await);
    assert_eq!(code, wm_rpc::CODE_INTERNAL);
    c.call_value(methods::WORKSPACES_LIST, &()).await.unwrap();
}

#[tokio::test]
async fn closing_the_server_fails_pending_calls_and_drops_clients() {
    let f = fixture().await;
    let c = Client::dial(opts(&f, "gui", Transport::Unix))
        .await
        .unwrap();
    let c2 = c.clone();
    // apps.list blocks until released; it never is.
    let pending = tokio::spawn(async move { c2.call_value(methods::APPS_LIST, &()).await });
    tokio::time::sleep(Duration::from_millis(100)).await;
    f.server.close();
    let r = tokio::time::timeout(Duration::from_secs(5), pending)
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(r, Err(RpcError::Closed)), "{r:?}");
    tokio::time::timeout(Duration::from_secs(5), c.closed())
        .await
        .unwrap();
    assert!(matches!(
        c.call_value(methods::WORKSPACES_LIST, &()).await,
        Err(RpcError::Closed)
    ));
    let _ = (&f.cancel, &f.dir);
}

#[tokio::test]
async fn client_count_follows_connections() {
    let f = fixture().await;
    assert_eq!(f.server.client_count(), 0);
    let c = Client::dial(opts(&f, "gui", Transport::Unix))
        .await
        .unwrap();
    assert_eq!(f.server.client_count(), 1);
    c.close();
    for _ in 0..50 {
        if f.server.client_count() == 0 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("connection was not released");
}

#[tokio::test]
async fn auto_transport_falls_back_to_tcp() {
    let f = fixture().await;
    // The socket file is gone (e.g. a client that cannot open it) but the
    // endpoint file is still published.
    let mut o = opts(&f, "gui", Transport::Auto);
    o.socket = Some(f.dir.path().join("missing.sock"));
    let c = Client::dial(o).await.unwrap();
    assert_eq!(c.info().version, "test");
}

#[tokio::test]
async fn unreachable_server_is_unavailable() {
    let dir = tempfile::Builder::new().prefix("wm").tempdir().unwrap();
    let o = Options {
        socket: Some(dir.path().join("none.sock")),
        ..Default::default()
    };
    // 20 attempts x 150ms; the start hook runs once, after the second failure.
    let started = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let s = started.clone();
    let o = Options {
        start: Some(Arc::new(move || {
            s.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        })),
        ..o
    };
    let e = Client::dial(o).await.err().unwrap();
    assert_eq!(e.kind, Kind::Unavailable);
    assert!(e.message.contains("cannot reach the server"));
    assert_eq!(started.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[test]
fn registration_check() {
    let server = Server::new(default_hello(ServerInfo::default), None);
    let err = server.check_registration().unwrap_err();
    assert!(err.starts_with("methods without handlers"), "{err}");
    for m in methods::METHODS {
        server.register(m.name, handler(|_, _| async { Ok(Value::Null) }));
    }
    server.check_registration().unwrap();
    server.register("bogus.method", handler(|_, _| async { Ok(Value::Null) }));
    let err = server.check_registration().unwrap_err();
    assert!(err.contains("handlers without methods"), "{err}");
    assert!(err.contains("bogus.method"));

    // Builtins (hello, subscribe, stop) may be left to the connection.
    let server = Server::new(default_hello(ServerInfo::default), None);
    for m in methods::METHODS {
        if ![methods::HELLO, methods::SUBSCRIBE, methods::STOP].contains(&m.name) {
            server.register(m.name, handler(|_, _| async { Ok(Value::Null) }));
        }
    }
    server.check_registration().unwrap();
}

#[tokio::test]
async fn raw_lines_match_the_go_wire_format() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let f = fixture().await;
    let s: Stream = connect_unix(&f.socket).await.unwrap();
    let (r, mut w) = tokio::io::split(s);
    let mut r = BufReader::new(r);
    w.write_all(b"{\"id\":7,\"method\":\"hello\",\"params\":{\"kind\":\"gui\"}}\r\n")
        .await
        .unwrap();
    let mut line = String::new();
    r.read_line(&mut line).await.unwrap();
    let v: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(v["id"], 7);
    assert_eq!(v["result"]["ok"], true);
    assert!(v.get("error").is_none());

    // A null result is still written ("result":null), and the reply order of
    // fields does not matter.
    server_null_result(&f).await;

    w.write_all(b"{\"id\":8,\"method\":\"nope\"}\n")
        .await
        .unwrap();
    line.clear();
    r.read_line(&mut line).await.unwrap();
    let v: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(v["id"], 8);
    assert_eq!(v["error"]["code"], -32601);
    assert_eq!(v["error"]["message"], "unknown method nope");
    assert!(v["error"].get("kind").is_none());

    // Garbage lines are ignored; the connection keeps working.
    w.write_all(b"not json\n{}\n{\"id\":9,\"method\":\"workspaces.list\"}\n")
        .await
        .unwrap();
    line.clear();
    r.read_line(&mut line).await.unwrap();
    let v: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(v["id"], 9);
    assert_eq!(v["result"], json!([]));
}

async fn server_null_result(f: &Fixture) {
    f.server.register(
        methods::NOTES_LIST,
        handler(|_, _| async { Ok(Value::Null) }),
    );
    let c = Client::dial(opts(f, "gui", Transport::Unix)).await.unwrap();
    let v = c.call_value(methods::NOTES_LIST, &()).await.unwrap();
    assert_eq!(v, Value::Null);
}
