//! What the GUI and the MCP server use to talk to the daemon: dial, handshake,
//! then call methods and receive events; auto-start the daemon on demand
//! (port of `shared/client`).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::sync::mpsc;
use wm_api::{ClientInfo, Error, Event, ServerInfo, SubscribeInput, methods};

use crate::conn::{Conn, RawEvent, RpcError};
use crate::transport::{connect_tcp_within, read_endpoint};

/// Launches the daemon when the socket is not reachable.
pub type StartFn = Arc<dyn Fn() -> Result<(), Error> + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Transport {
    /// AF_UNIX socket first, then the TCP endpoint in `wmd.endpoint`.
    #[default]
    Auto,
    /// Only the AF_UNIX socket (what the Go client does).
    Unix,
    /// Only the loopback TCP endpoint (with its token).
    Tcp,
}

/// Configures a connection.
#[derive(Default, Clone)]
pub struct Options {
    /// `"agent"` or `"gui"`; decides what the server allows and whether private
    /// values are shown. Empty means `"agent"`.
    pub kind: String,
    /// Optional client name, sent in hello.
    pub name: String,
    /// The client's build version, sent in hello.
    pub version: String,
    /// Overrides the default socket path (the endpoint file is looked up next
    /// to it).
    pub socket: Option<PathBuf>,
    pub transport: Transport,
    /// Invoked once if the daemon is unreachable (tests leave it `None`).
    pub start: Option<StartFn>,
}

/// A connection to the daemon, past the handshake.
#[derive(Clone)]
pub struct Client {
    conn: Conn,
    info: ServerInfo,
    kind: String,
}

/// Pushed events for one subscription, in order. Ends (`None`) when the
/// connection closes.
pub struct Subscription {
    rx: mpsc::UnboundedReceiver<RawEvent>,
}

impl Subscription {
    /// The next event, decoded. Payloads that are not events are skipped.
    pub async fn recv(&mut self) -> Option<Event> {
        loop {
            let raw = self.rx.recv().await?;
            if let Some(ev) = raw.parse() {
                return Some(ev);
            }
        }
    }

    /// The next event with its payload undecoded (a runner status, a terminal
    /// chunk, ...), as in Go's `SubscribeRaw`.
    pub async fn recv_raw(&mut self) -> Option<Value> {
        self.rx.recv().await.map(|r| r.data)
    }
}

/// How long dialing keeps retrying (the daemon may be starting).
const DIAL_DEADLINE: Duration = Duration::from_secs(3);
/// First pause between attempts; it doubles up to [`MAX_RETRY_DELAY`].
const FIRST_RETRY_DELAY: Duration = Duration::from_millis(10);
const MAX_RETRY_DELAY: Duration = Duration::from_millis(150);
/// Connect limit for the TCP endpoint while retrying: a stale `wmd.endpoint`
/// must not cost the OS's refused-connect retries (about 2 s on Windows).
const TCP_ATTEMPT_TIMEOUT: Duration = Duration::from_millis(250);

impl Client {
    /// Connects, handshakes and returns a ready client. When the daemon is
    /// unreachable and `opts.start` is set it is launched and the dial retried
    /// for up to 3 s (the daemon starts after the first failure; attempts are
    /// 10 ms apart at first, doubling up to 150 ms).
    pub async fn dial(opts: Options) -> Result<Client, Error> {
        let kind = if opts.kind.is_empty() {
            // Least privilege: an unnamed client is an agent, not the GUI.
            wm_api::CLIENT_AGENT.to_string()
        } else {
            opts.kind.clone()
        };
        let socket = opts.socket.clone().unwrap_or_else(wm_api::socket_path);
        let endpoint = socket.with_file_name("wmd.endpoint");

        let (conn, token) = dial_retry(&socket, &endpoint, opts.transport, opts.start).await?;

        let info = ClientInfo {
            kind: kind.clone(),
            name: opts.name,
            version: opts.version,
            token: token.unwrap_or_default(),
        };
        let reply: Result<Value, RpcError> = conn.call(methods::HELLO, &info).await;
        let reply = match reply {
            Ok(v) => v,
            Err(e) => {
                conn.close();
                return Err(e.into());
            }
        };
        let server = reply
            .get("server")
            .cloned()
            .and_then(|s| serde_json::from_value(s).ok())
            .unwrap_or_default();
        Ok(Client {
            conn,
            info: server,
            kind,
        })
    }

    /// The server's handshake reply.
    pub fn info(&self) -> &ServerInfo {
        &self.info
    }

    /// What the client told the server it is.
    pub fn kind(&self) -> &str {
        &self.kind
    }

    /// The underlying connection.
    pub fn conn(&self) -> &Conn {
        &self.conn
    }

    /// Runs a method and decodes the result.
    pub async fn call<R: DeserializeOwned, P: Serialize + ?Sized>(
        &self,
        method: &str,
        params: &P,
    ) -> Result<R, RpcError> {
        self.conn.call(method, params).await
    }

    /// Runs a method and returns the raw result.
    pub async fn call_value<P: Serialize + ?Sized>(
        &self,
        method: &str,
        params: &P,
    ) -> Result<Value, RpcError> {
        self.conn.call_value(method, params).await
    }

    /// Starts the event channel and tells the server what to push. Calling it
    /// again replaces the earlier subscription.
    pub async fn subscribe(&self, filter: &SubscribeInput) -> Result<Subscription, RpcError> {
        let rx = self.conn.events();
        self.conn.call_value(methods::SUBSCRIBE, filter).await?;
        Ok(Subscription { rx })
    }

    /// Resolves when the connection to the server ends.
    pub async fn closed(&self) {
        self.conn.closed().await;
    }

    /// Disconnects.
    pub fn close(&self) {
        self.conn.close();
    }
}

async fn dial_once(
    socket: &Path,
    endpoint: &Path,
    transport: Transport,
) -> Result<(Conn, Option<String>), String> {
    let mut last = String::new();
    if transport != Transport::Tcp {
        match Conn::dial(socket).await {
            Ok(c) => return Ok((c, None)),
            Err(e) => last = e.to_string(),
        }
    }
    if transport != Transport::Unix {
        match read_endpoint(endpoint) {
            Ok(ep) => match connect_tcp_within(&ep.addr, TCP_ATTEMPT_TIMEOUT).await {
                Ok(s) => return Ok((Conn::new(s), Some(ep.token))),
                Err(e) => last = format!("{last}; tcp {}: {e}", ep.addr),
            },
            Err(e) => last = format!("{last}; endpoint file: {e}"),
        }
    }
    Err(last)
}

async fn dial_retry(
    socket: &Path,
    endpoint: &Path,
    transport: Transport,
    start: Option<StartFn>,
) -> Result<(Conn, Option<String>), Error> {
    let deadline = tokio::time::Instant::now() + DIAL_DEADLINE;
    let mut delay = FIRST_RETRY_DELAY;
    let mut started = false;
    let last = loop {
        let last = match dial_once(socket, endpoint, transport).await {
            Ok(r) => return Ok(r),
            Err(e) => e,
        };
        if !started && let Some(start) = &start {
            started = true;
            start()?;
        }
        let now = tokio::time::Instant::now();
        if now >= deadline {
            break last;
        }
        tokio::time::sleep(delay.min(deadline - now)).await;
        delay = (delay * 2).min(MAX_RETRY_DELAY);
    };
    Err(Error::unavailable(format!(
        "cannot reach the server at {}: {last}",
        socket.display()
    )))
}

/// A [`StartFn`] that launches this executable in `daemon` mode, detached so it
/// outlives the client. `WM_DAEMON` overrides the executable (it must accept the
/// `daemon` argument). The daemon gets the client's data folder, so
/// `WM_DATA_DIR` isolates both ends.
pub fn start_daemon() -> StartFn {
    Arc::new(|| {
        let exe = match std::env::var_os("WM_DAEMON").filter(|v| !v.is_empty()) {
            Some(p) => PathBuf::from(p),
            None => std::env::current_exe()
                .map_err(|e| Error::unavailable(format!("finding the daemon executable: {e}")))?,
        };
        let mut cmd = std::process::Command::new(exe);
        cmd.arg("daemon")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .env("WM_DATA_DIR", wm_api::data_dir());
        detach(&mut cmd);
        let mut child = cmd
            .spawn()
            .map_err(|e| Error::unavailable(format!("starting the daemon: {e}")))?;
        // Reap it if it exits while we are still running.
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    })
}

/// Own session, so the daemon keeps running after the client exits.
#[cfg(unix)]
fn detach(cmd: &mut std::process::Command) {
    use std::os::unix::process::CommandExt;
    // SAFETY: setsid is async-signal-safe and runs between fork and exec.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

/// Own process group and no console window (CREATE_NEW_PROCESS_GROUP |
/// CREATE_NO_WINDOW, the flags the Go client uses).
#[cfg(windows)]
fn detach(cmd: &mut std::process::Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
}
