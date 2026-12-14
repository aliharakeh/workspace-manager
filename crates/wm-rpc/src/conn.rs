//! A client connection: id correlation, an event channel, and failure of all
//! pending calls when the link drops (port of `shared/rpc/client.go`).

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use crate::server::gather;
use crate::transport::{Stream, connect_tcp, connect_unix};
use crate::wire::{Message, parse_line, to_line};

/// Why a call failed.
#[derive(Debug, thiserror::Error)]
pub enum RpcError {
    /// The server answered with an error.
    #[error("{message}")]
    Server {
        code: i64,
        message: String,
        kind: wm_api::Kind,
    },
    /// The connection is gone (or closed while the call was pending).
    #[error("connection to the server closed")]
    Closed,
    /// The result could not be decoded into the requested type.
    #[error("decoding the reply: {0}")]
    Decode(#[from] serde_json::Error),
}

impl RpcError {
    /// The error kind, like Go's `api.KindOf` (default `Failed`).
    pub fn kind(&self) -> wm_api::Kind {
        match self {
            RpcError::Server { kind, .. } => *kind,
            _ => wm_api::Kind::Failed,
        }
    }
}

impl From<RpcError> for wm_api::Error {
    fn from(e: RpcError) -> Self {
        wm_api::Error::new(e.kind(), e.to_string())
    }
}

/// A pushed notification as it came off the wire: the event name and its
/// payload (for the daemon's events, a serialized `wm_api::Event`).
#[derive(Debug, Clone)]
pub struct RawEvent {
    pub event: String,
    pub data: Value,
}

impl RawEvent {
    /// Decodes the payload as a `wm_api::Event`.
    pub fn parse(self) -> Option<wm_api::Event> {
        serde_json::from_value(self.data).ok()
    }
}

type Pending = HashMap<i64, oneshot::Sender<Result<Message, RpcError>>>;

struct Inner {
    tx: mpsc::UnboundedSender<Vec<u8>>,
    pending: Mutex<Pending>,
    events: Mutex<Option<mpsc::UnboundedSender<RawEvent>>>,
    next_id: AtomicI64,
    closed: AtomicBool,
    done: CancellationToken,
}

/// A client connection to the daemon. Clone-able; all clones share the link.
/// The caller must send `hello` (with the token over TCP) before any other call.
#[derive(Clone)]
pub struct Conn {
    inner: Arc<Inner>,
}

impl Conn {
    /// Connects to the AF_UNIX socket at `path`.
    pub async fn dial(path: &Path) -> std::io::Result<Conn> {
        Ok(Conn::new(connect_unix(path).await?))
    }

    /// Connects to a loopback TCP endpoint (`127.0.0.1:port`).
    pub async fn dial_tcp(addr: &str) -> std::io::Result<Conn> {
        Ok(Conn::new(connect_tcp(addr).await?))
    }

    /// Wraps an already connected stream.
    pub fn new(stream: Stream) -> Conn {
        let (rd, mut wr) = tokio::io::split(stream);
        let (tx, mut rx) = mpsc::unbounded_channel::<Vec<u8>>();
        let inner = Arc::new(Inner {
            tx,
            pending: Mutex::new(HashMap::new()),
            events: Mutex::new(None),
            next_id: AtomicI64::new(0),
            closed: AtomicBool::new(false),
            done: CancellationToken::new(),
        });

        let w = inner.clone();
        tokio::spawn(async move {
            let mut batch = Vec::new();
            loop {
                tokio::select! {
                    _ = w.done.cancelled() => break,
                    line = rx.recv() => match line {
                        Some(l) => {
                            gather(&mut batch, l, &mut rx);
                            if wr.write_all(&batch).await.is_err() || wr.flush().await.is_err() {
                                w.fail();
                                break;
                            }
                        }
                        None => break,
                    },
                }
            }
            let _ = wr.shutdown().await;
        });

        let r = inner.clone();
        tokio::spawn(async move {
            let mut reader = BufReader::new(rd);
            let mut buf = Vec::new();
            loop {
                buf.clear();
                let n = tokio::select! {
                    _ = r.done.cancelled() => break,
                    n = reader.read_until(b'\n', &mut buf) => n,
                };
                if let Some(msg) = parse_line(&buf) {
                    r.deliver(msg);
                }
                if !matches!(n, Ok(k) if k > 0) {
                    break;
                }
            }
            r.fail();
        });

        Conn { inner }
    }

    /// Starts receiving pushed notifications. Events that arrive before this
    /// call are dropped (as in Go, where the handler must be set first); a
    /// second call replaces the first receiver. Events are delivered in order
    /// and never block the read loop, so a consumer may call back into the
    /// connection. The channel closes when the connection does.
    pub fn events(&self) -> mpsc::UnboundedReceiver<RawEvent> {
        let (tx, rx) = mpsc::unbounded_channel();
        *self.inner.events.lock().unwrap() = Some(tx);
        rx
    }

    /// Resolves when the connection fails or is closed.
    pub async fn closed(&self) {
        self.inner.done.cancelled().await;
    }

    pub fn is_closed(&self) -> bool {
        self.inner.closed.load(Ordering::SeqCst)
    }

    /// Runs a method and returns the raw result (`Null` when the reply has none).
    pub async fn call_value<P: Serialize + ?Sized>(
        &self,
        method: &str,
        params: &P,
    ) -> Result<Value, RpcError> {
        let params = serde_json::to_value(params)?;
        let msg = self.call_raw(method, params).await?;
        Ok(msg.result.unwrap_or(Value::Null))
    }

    /// Runs a method and decodes the result.
    pub async fn call<R: DeserializeOwned, P: Serialize + ?Sized>(
        &self,
        method: &str,
        params: &P,
    ) -> Result<R, RpcError> {
        Ok(serde_json::from_value(
            self.call_value(method, params).await?,
        )?)
    }

    async fn call_raw(&self, method: &str, params: Value) -> Result<Message, RpcError> {
        let (tx, rx) = oneshot::channel();
        let id = self.inner.next_id.fetch_add(1, Ordering::SeqCst) + 1;
        {
            let mut pending = self.inner.pending.lock().unwrap();
            if self.inner.closed.load(Ordering::SeqCst) {
                return Err(RpcError::Closed);
            }
            pending.insert(id, tx);
        }
        let line = to_line(&Message {
            id: Some(id),
            method: Some(method.to_string()),
            // Go omits params when nil; a JSON null is the same to the server.
            params: if params.is_null() { None } else { Some(params) },
            ..Default::default()
        })
        .ok_or(RpcError::Closed)?;
        if self.inner.tx.send(line).is_err() {
            self.inner.pending.lock().unwrap().remove(&id);
            return Err(RpcError::Closed);
        }
        match rx.await {
            Ok(r) => r,
            Err(_) => Err(RpcError::Closed),
        }
    }

    /// Closes the connection, failing pending calls.
    pub fn close(&self) {
        self.inner.fail();
    }
}

impl Inner {
    fn deliver(&self, msg: Message) {
        if let Some(event) = msg.event.clone().filter(|e| !e.is_empty()) {
            if let Some(tx) = self.events.lock().unwrap().as_ref() {
                let _ = tx.send(RawEvent {
                    event,
                    data: msg.data.unwrap_or(Value::Null),
                });
            }
            return;
        }
        if let Some(id) = msg.id {
            let tx = self.pending.lock().unwrap().remove(&id);
            if let Some(tx) = tx {
                let res = match msg.error {
                    Some(e) => Err(RpcError::Server {
                        code: e.code,
                        message: e.message,
                        kind: wm_api::Kind::parse(&e.kind),
                    }),
                    None => Ok(msg),
                };
                let _ = tx.send(res);
            }
        }
    }

    /// Answers every pending call and marks the connection closed.
    fn fail(&self) {
        let pending = {
            let mut p = self.pending.lock().unwrap();
            if self.closed.swap(true, Ordering::SeqCst) {
                return;
            }
            std::mem::take(&mut *p)
        };
        self.done.cancel();
        // End the event stream.
        self.events.lock().unwrap().take();
        for (_, tx) in pending {
            let _ = tx.send(Err(RpcError::Closed));
        }
    }
}
