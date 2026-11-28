//! The server end: accepts connections, enforces the `hello` gate, dispatches
//! requests concurrently and pushes filtered events (port of
//! `shared/rpc/server.go` and `register.go`).

use std::collections::{BTreeSet, HashMap};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use wm_api::{ClientInfo, Error, Event, Kind, ServerInfo, SubscribeInput, methods};

use crate::transport::{LocalListener, Stream};
use crate::wire::{
    CODE_DOMAIN, CODE_INTERNAL, CODE_METHOD_UNKNOWN, Message, WireError, parse_line, to_line,
};

pub type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;
pub type HandlerFuture = BoxFuture<Result<Value, Error>>;

/// Per-request context. `kind` is the client kind reported by hello
/// (`"agent"` or `"gui"`) and decides whether private values are shown
/// (Go: `ClientKindContextKey`).
#[derive(Debug, Clone)]
pub struct Ctx {
    pub kind: String,
    pub conn_id: u64,
}

impl Ctx {
    pub fn is_gui(&self) -> bool {
        self.kind == wm_api::CLIENT_GUI
    }
}

/// Runs one method. The params are the raw JSON the client sent (`Null` when
/// absent); the result is serialized back to the caller.
pub type Handler = Arc<dyn Fn(Ctx, Value) -> HandlerFuture + Send + Sync>;

/// Handles the handshake: returns the client's info (empty kind is treated as
/// an agent) and the reply.
pub type HelloFn = Arc<dyn Fn(Value) -> Result<(ClientInfo, Value), Error> + Send + Sync>;

/// Decides whether a client kind may call a method; consulted on every request.
pub type PermitFn = Arc<dyn Fn(&str, &str) -> bool + Send + Sync>;

/// Collects the methods a server serves; the handler registry takes one.
pub trait Registerer {
    fn handle(&self, method: &str, h: Handler);
}

/// Wraps an async closure over raw params as a [`Handler`].
pub fn handler<F, Fut>(f: F) -> Handler
where
    F: Fn(Ctx, Value) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<Value, Error>> + Send + 'static,
{
    Arc::new(move |ctx, v| Box::pin(f(ctx, v)))
}

/// Wraps a typed async function as a [`Handler`]. Absent or `null` params
/// become `P::default()` (as in Go's `decode`); bad params give an `invalid`
/// error.
pub fn typed<P, R, F, Fut>(f: F) -> Handler
where
    P: DeserializeOwned + Default + Send + 'static,
    R: Serialize + Send + 'static,
    F: Fn(Ctx, P) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<R, Error>> + Send + 'static,
{
    Arc::new(move |ctx, v| {
        let parsed = if v.is_null() {
            Ok(P::default())
        } else {
            serde_json::from_value::<P>(strip_nulls(v))
                .map_err(|e| Error::invalid(format!("invalid parameters: {e}")))
        };
        match parsed {
            Err(e) => Box::pin(async move { Err(e) }),
            Ok(p) => {
                let fut = f(ctx, p);
                Box::pin(async move {
                    let r = fut.await?;
                    serde_json::to_value(r).map_err(|e| Error::failed(e.to_string()))
                })
            }
        }
    })
}

/// Drops object members whose value is `null`, recursively. Go's decoder
/// treats a JSON `null` as "leave the zero value" for every non-pointer field,
/// and a pointer field as unset, which is what a missing key means here too, so
/// removing them gives serde the same reading.
fn strip_nulls(v: Value) -> Value {
    match v {
        Value::Object(m) => Value::Object(
            m.into_iter()
                .filter(|(_, v)| !v.is_null())
                .map(|(k, v)| (k, strip_nulls(v)))
                .collect(),
        ),
        Value::Array(a) => Value::Array(a.into_iter().map(strip_nulls).collect()),
        other => other,
    }
}

/// The standard hello: parses [`ClientInfo`] from the params and replies
/// `{"ok": true, "server": info}`. `info` is evaluated per call so the daemon
/// can report its current values.
pub fn default_hello(info: impl Fn() -> ServerInfo + Send + Sync + 'static) -> HelloFn {
    Arc::new(move |params| {
        let ci: ClientInfo = if params.is_null() {
            ClientInfo::default()
        } else {
            serde_json::from_value(params).unwrap_or_default()
        };
        Ok((ci, json!({"ok": true, "server": info()})))
    })
}

/// The daemon's permit rule: hello/subscribe/stop for everyone; other methods
/// must be in the registry, and non-`agent` ones are GUI-only.
pub fn permit_by_registry() -> PermitFn {
    Arc::new(|kind, method| {
        if method == methods::HELLO || method == methods::SUBSCRIBE || method == methods::STOP {
            return true;
        }
        match methods::find_method(method) {
            Some(m) => m.agent || kind == wm_api::CLIENT_GUI,
            None => false,
        }
    })
}

struct ConnShared {
    id: u64,
    tx: mpsc::UnboundedSender<Vec<u8>>,
    state: Mutex<ConnState>,
    cancel: CancellationToken,
}

#[derive(Default)]
struct ConnState {
    kind: String,
    filter: SubscribeInput,
}

impl ConnShared {
    fn kind(&self) -> String {
        self.state.lock().unwrap().kind.clone()
    }

    fn send(&self, msg: &Message) {
        if let Some(line) = to_line(msg) {
            let _ = self.tx.send(line);
        }
    }

    fn reply(&self, id: Option<i64>, res: Result<Value, Error>) {
        let mut out = Message {
            id,
            ..Default::default()
        };
        match res {
            Ok(v) => out.result = Some(v),
            Err(e) => {
                out.error = Some(WireError {
                    code: CODE_DOMAIN,
                    message: e.message,
                    kind: e.kind.as_str().to_string(),
                })
            }
        }
        self.send(&out);
    }

    fn reply_wire(&self, id: Option<i64>, code: i64, message: String) {
        self.send(&Message {
            id,
            error: Some(WireError {
                code,
                message,
                kind: String::new(),
            }),
            ..Default::default()
        });
    }
}

struct Inner {
    handlers: RwLock<HashMap<String, Handler>>,
    hello: HelloFn,
    permit: Option<PermitFn>,
    conns: Mutex<HashMap<u64, Arc<ConnShared>>>,
    next_conn: AtomicU64,
    closed: CancellationToken,
}

/// A server: register handlers, then [`serve`](Server::serve) one or more
/// listeners. Cheap to clone (shared state).
#[derive(Clone)]
pub struct Server {
    inner: Arc<Inner>,
}

impl Server {
    /// `hello` handles the handshake; `permit` may be `None`, which allows
    /// every registered method.
    pub fn new(hello: HelloFn, permit: Option<PermitFn>) -> Self {
        Self {
            inner: Arc::new(Inner {
                handlers: RwLock::new(HashMap::new()),
                hello,
                permit,
                conns: Mutex::new(HashMap::new()),
                next_conn: AtomicU64::new(1),
                closed: CancellationToken::new(),
            }),
        }
    }

    /// Adds a handler for a method (replacing any earlier one).
    pub fn register(&self, method: &str, h: Handler) {
        self.inner
            .handlers
            .write()
            .unwrap()
            .insert(method.to_string(), h);
    }

    /// Compares the registered handlers with `wm_api::METHODS`, so a missing or
    /// extra handler is caught at startup. `hello` and `events.subscribe` are
    /// served by the connection itself; `server.stop` is registered by the
    /// daemon after this check (as in Go), so these three may be absent.
    pub fn check_registration(&self) -> Result<(), String> {
        let handlers = self.inner.handlers.read().unwrap();
        let builtin = [methods::HELLO, methods::SUBSCRIBE, methods::STOP];
        let missing: BTreeSet<&str> = methods::METHODS
            .iter()
            .map(|m| m.name)
            .filter(|n| !handlers.contains_key(*n) && !builtin.contains(n))
            .collect();
        let extra: BTreeSet<&str> = handlers
            .keys()
            .map(String::as_str)
            .filter(|n| methods::find_method(n).is_none())
            .collect();
        if !missing.is_empty() {
            return Err(format!("methods without handlers: {missing:?}"));
        }
        if !extra.is_empty() {
            return Err(format!("handlers without methods: {extra:?}"));
        }
        Ok(())
    }

    /// Accepts connections on a local (AF_UNIX) listener until `cancel` fires or
    /// the server is closed. Its connections are trusted as the same user, so
    /// no token is needed.
    pub async fn serve(
        &self,
        listener: LocalListener,
        cancel: CancellationToken,
    ) -> std::io::Result<()> {
        self.accept_loop(listener, None, cancel).await
    }

    /// [`serve`](Server::serve) for the loopback TCP listener: any local
    /// process can reach it, so a connection must present `token` in its hello
    /// before anything else.
    pub async fn serve_token(
        &self,
        listener: LocalListener,
        token: String,
        cancel: CancellationToken,
    ) -> std::io::Result<()> {
        self.accept_loop(listener, Some(token), cancel).await
    }

    async fn accept_loop(
        &self,
        mut listener: LocalListener,
        token: Option<String>,
        cancel: CancellationToken,
    ) -> std::io::Result<()> {
        loop {
            let stream = tokio::select! {
                _ = cancel.cancelled() => return Ok(()),
                _ = self.inner.closed.cancelled() => return Ok(()),
                r = listener.accept() => r?,
            };
            let inner = self.inner.clone();
            let token = token.clone();
            tokio::spawn(run_conn(inner, stream, token));
        }
    }

    /// Pushes a notification to every connection whose filter accepts it.
    /// Never blocks: each connection has an unbounded outbound queue.
    pub fn broadcast(&self, ev: &Event) {
        let conns: Vec<Arc<ConnShared>> =
            self.inner.conns.lock().unwrap().values().cloned().collect();
        let mut line: Option<Vec<u8>> = None;
        for c in conns {
            let matches = c.state.lock().unwrap().filter.matches(ev);
            if !matches {
                continue;
            }
            if line.is_none() {
                let Ok(data) = serde_json::to_value(ev) else {
                    return;
                };
                line = to_line(&Message {
                    event: Some(ev.kind.clone()),
                    data: Some(data),
                    ..Default::default()
                });
            }
            if let Some(l) = &line {
                let _ = c.tx.send(l.clone());
            }
        }
    }

    /// How many clients are connected (the daemon stays up while someone is
    /// listening, even with nothing running).
    pub fn client_count(&self) -> usize {
        self.inner.conns.lock().unwrap().len()
    }

    /// Drops every connection and stops every listener.
    pub fn close(&self) {
        self.inner.closed.cancel();
        let conns: Vec<_> = self.inner.conns.lock().unwrap().drain().collect();
        for (_, c) in conns {
            c.cancel.cancel();
        }
    }
}

impl Registerer for Server {
    fn handle(&self, method: &str, h: Handler) {
        self.register(method, h);
    }
}

fn token_ok(params: &Option<Value>, token: &str) -> bool {
    let Some(Value::Object(o)) = params else {
        return false;
    };
    let Some(Value::String(got)) = o.get("token") else {
        return false;
    };
    // Constant-time comparison (length is not secret: tokens are fixed size).
    let (a, b) = (got.as_bytes(), token.as_bytes());
    let mut diff = (a.len() ^ b.len()) as u8;
    for i in 0..a.len().min(b.len()) {
        diff |= a[i] ^ b[i];
    }
    diff == 0
}

async fn run_conn(inner: Arc<Inner>, stream: Stream, token: Option<String>) {
    let (rd, mut wr) = tokio::io::split(stream);
    let (tx, mut rx) = mpsc::unbounded_channel::<Vec<u8>>();
    let cancel = inner.closed.child_token();
    let conn = Arc::new(ConnShared {
        id: inner.next_conn.fetch_add(1, Ordering::Relaxed),
        tx,
        state: Mutex::new(ConnState::default()),
        cancel: cancel.clone(),
    });
    inner.conns.lock().unwrap().insert(conn.id, conn.clone());

    let wcancel = cancel.clone();
    let writer = tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = wcancel.cancelled() => break,
                line = rx.recv() => match line {
                    Some(l) => {
                        if wr.write_all(&l).await.is_err() || wr.flush().await.is_err() {
                            break;
                        }
                    }
                    None => break,
                },
            }
        }
        let _ = wr.shutdown().await;
    });

    let mut reader = BufReader::new(rd);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        let n = tokio::select! {
            _ = cancel.cancelled() => break,
            r = reader.read_until(b'\n', &mut buf) => r,
        };
        let eof = !matches!(n, Ok(k) if k > 0);
        if let Some(msg) = parse_line(&buf)
            && let Some(method) = msg.method.clone().filter(|m| !m.is_empty())
        {
            if method == methods::HELLO {
                // Handled inline so the next line on this connection
                // always sees the kind the handshake set.
                handle_hello(&inner, &conn, msg, token.as_deref());
            } else {
                // Requests run concurrently: a long call must not block
                // the control calls that drive it on the same connection.
                tokio::spawn(dispatch(inner.clone(), conn.clone(), method, msg));
            }
        }
        if eof {
            break;
        }
    }

    cancel.cancel();
    inner.conns.lock().unwrap().remove(&conn.id);
    let _ = writer.await;
}

fn handle_hello(inner: &Inner, conn: &ConnShared, msg: Message, token: Option<&str>) {
    let id = msg.id;
    if let Some(t) = token
        && !t.is_empty()
        && !token_ok(&msg.params, t)
    {
        conn.reply(id, Err(Error::unavailable("invalid or missing token")));
        return;
    }
    match (inner.hello)(msg.params.unwrap_or(Value::Null)) {
        Ok((mut info, result)) => {
            if info.kind.is_empty() {
                // Least privilege: a client that does not say what it is is
                // treated as an agent, never the GUI.
                info.kind = wm_api::CLIENT_AGENT.to_string();
            }
            conn.state.lock().unwrap().kind = info.kind;
            conn.reply(id, Ok(result));
        }
        Err(e) => conn.reply(id, Err(e)),
    }
}

async fn dispatch(inner: Arc<Inner>, conn: Arc<ConnShared>, method: String, msg: Message) {
    let id = msg.id;
    let params = msg.params.unwrap_or(Value::Null);

    // The kind decides what a client may call and what is hidden from it, so
    // nothing runs before hello sets it.
    let kind = conn.kind();
    if kind.is_empty() {
        conn.reply(
            id,
            Err(Error::unavailable(format!(
                "client must send hello before \"{method}\""
            ))),
        );
        return;
    }

    if method == methods::SUBSCRIBE {
        let parsed = if params.is_null() {
            Ok(SubscribeInput::default())
        } else {
            serde_json::from_value::<SubscribeInput>(params)
        };
        match parsed {
            Ok(f) => {
                conn.state.lock().unwrap().filter = f;
                conn.reply(id, Ok(json!({"ok": true})));
            }
            Err(e) => conn.reply(
                id,
                Err(Error::new(
                    Kind::Invalid,
                    format!("invalid subscribe filter: {e}"),
                )),
            ),
        }
        return;
    }

    let h = inner.handlers.read().unwrap().get(&method).cloned();
    let Some(h) = h else {
        conn.reply_wire(id, CODE_METHOD_UNKNOWN, format!("unknown method {method}"));
        return;
    };
    if let Some(permit) = &inner.permit
        && !permit(&kind, &method)
    {
        conn.reply(
            id,
            Err(Error::unavailable(format!(
                "method \"{method}\" is not available to this client"
            ))),
        );
        return;
    }
    let ctx = Ctx {
        kind,
        conn_id: conn.id,
    };
    // Run on its own task so a panicking handler fails the request, not the
    // connection.
    match tokio::spawn(h(ctx, params)).await {
        Ok(res) => conn.reply(id, res),
        Err(e) => {
            tracing::error!("handler for {method} failed: {e}");
            conn.reply_wire(id, CODE_INTERNAL, format!("handler for {method} panicked"));
        }
    }
}
