//! Daemon lifecycle (port of `daemon.go`, `start.go`, `lock_*.go`): the
//! data-folder lock, the unix socket and loopback TCP endpoint, idle exit,
//! `server.stop` and the registration check.

use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::json;
use wm_api::{DataChanged, EVENT_DATA_CHANGED, ServerInfo, methods};
use wm_db::Db;
use wm_rpc::{
    CancellationToken, Server, default_hello, handler, listen_local, listen_tcp, permit_by_registry,
};

use crate::handlers::Registry;
use crate::ops::{Ops, Publisher};

/// How long the server stays up with no client activity and nothing running.
/// Run sessions count as activity, so a started app keeps it alive.
pub const IDLE_EXIT: Duration = Duration::from_secs(10 * 60);

/// How often the daemon looks for writes to checkpoint: the log reaches the
/// main file between one and two ticks after writes pause.
const CHECKPOINT_TICK: Duration = Duration::from_secs(2);

/// What the idle watcher and the publisher share.
struct Shared {
    server: Server,
    last: Mutex<Instant>,
}

impl Shared {
    fn touch(&self) {
        *self.last.lock().unwrap() = Instant::now();
    }

    /// Serialized once, straight to the wire line, and only when a
    /// subscribed client wants it.
    fn broadcast<T: serde::Serialize + ?Sized>(&self, typ: &str, app_id: i64, data: &T) {
        self.touch();
        self.server.broadcast_data(typ, app_id, data);
    }
}

impl Publisher for Shared {
    fn publish(&self, typ: &str, app_id: i64, data: serde_json::Value) {
        self.broadcast(typ, app_id, &data);
    }

    fn changed(&self, entity: &str, ids: &[i64]) {
        let d = DataChanged {
            entity: entity.to_string(),
            ids: ids.to_vec(),
        };
        self.broadcast(EVENT_DATA_CHANGED, 0, &d);
    }
}

/// The running server.
pub struct Daemon {
    pub ops: Arc<Ops>,
    server: Server,
    shared: Arc<Shared>,
    data_dir: PathBuf,
    logger: Option<Mutex<File>>,
    stop: CancellationToken,
    idle_exit: Mutex<Duration>,
    idle_tick: Duration,
}

impl Daemon {
    /// Prepares the server: operations and the method table. Fails when a
    /// method has no handler or a handler has no method.
    pub fn new(db: Arc<Db>, log: Option<File>) -> Result<Arc<Daemon>, String> {
        let data_dir = db.data_dir().to_path_buf();
        let hello_dir = data_dir.clone();
        let hello_shared: Arc<Mutex<Option<Arc<Shared>>>> = Arc::new(Mutex::new(None));
        let hs = hello_shared.clone();
        let server = Server::new(
            default_hello(move || {
                if let Some(s) = hs.lock().unwrap().as_ref() {
                    s.touch();
                }
                ServerInfo {
                    version: wm_api::VERSION.to_string(),
                    started_at: now_millis(),
                    data_dir: hello_dir.to_string_lossy().into_owned(),
                    socket: hello_dir.join("wmd.sock").to_string_lossy().into_owned(),
                }
            }),
            Some(permit_by_registry()),
        );
        let shared = Arc::new(Shared {
            server: server.clone(),
            last: Mutex::new(Instant::now()),
        });
        *hello_shared.lock().unwrap() = Some(shared.clone());

        let ops = Arc::new(crate::ops::build(
            db,
            shared.clone() as Arc<dyn Publisher>,
            {
                let s = shared.clone();
                Arc::new(move |app_id, event: wm_services::RunnerEvent| {
                    s.broadcast(wm_api::EVENT_RUNNER, app_id, &event);
                })
            },
        ));

        let reg = Registry::new(ops.clone(), &server);
        reg.register_all();
        server.check_registration()?;

        let stop = CancellationToken::new();
        let stop_h = stop.clone();
        server.register(
            methods::STOP,
            handler(move |_, _| {
                let stop = stop_h.clone();
                async move {
                    tokio::spawn(async move {
                        // Let the reply reach the client before the socket goes away.
                        tokio::time::sleep(Duration::from_millis(100)).await;
                        stop.cancel();
                    });
                    Ok(json!({"ok": true}))
                }
            }),
        );

        let mut idle = IDLE_EXIT;
        if let Ok(v) = std::env::var("WM_DAEMON_IDLE")
            && let Some(d) = parse_duration(&v)
        {
            idle = d;
        }
        Ok(Arc::new(Daemon {
            ops,
            server,
            shared,
            data_dir,
            logger: log.map(Mutex::new),
            stop,
            idle_exit: Mutex::new(idle),
            idle_tick: Duration::from_secs(30).min((idle / 4).max(Duration::from_millis(50))),
        }))
    }

    /// Ends the server gracefully; the run loop stops the runner.
    pub fn stop(&self) {
        self.stop.cancel();
    }

    /// Overrides the idle limit (tests).
    pub fn set_idle_exit(&self, d: Duration) {
        *self.idle_exit.lock().unwrap() = d;
    }

    pub fn socket_path(&self) -> PathBuf {
        self.data_dir.join("wmd.sock")
    }

    pub fn endpoint_path(&self) -> PathBuf {
        self.data_dir.join("wmd.endpoint")
    }

    /// Serves until `cancel` fires, `stop` is called, or the server is idle
    /// with nothing running. The caller holds the data-folder lock.
    pub async fn run(self: &Arc<Self>, cancel: CancellationToken) -> std::io::Result<()> {
        let socket = self.socket_path();
        let ln = listen_local(&socket)
            .map_err(|e| std::io::Error::other(format!("opening the socket: {e}")))?;

        let serve_cancel = cancel.child_token();
        {
            let (stop, c, sc) = (self.stop.clone(), cancel.clone(), serve_cancel.clone());
            tokio::spawn(async move {
                tokio::select! {
                    _ = stop.cancelled() => sc.cancel(),
                    _ = c.cancelled() => {}
                }
            });
        }
        tokio::spawn(self.clone().watch_idle(serve_cancel.clone()));
        tokio::spawn(self.clone().checkpoint_when_quiet(serve_cancel.clone()));

        // A loopback TCP endpoint for clients that cannot open the unix socket
        // (Node on Windows). Connections must present the token in the endpoint
        // file, which only this user can read.
        let (tcp, ep) = listen_tcp()
            .await
            .map_err(|e| std::io::Error::other(format!("opening the TCP endpoint: {e}")))?;
        let addr = ep.addr.clone();
        wm_rpc::publish_endpoint(&self.endpoint_path(), &ep.clone().into())?;
        {
            let (server, c, token) = (self.server.clone(), serve_cancel.clone(), ep.token.clone());
            tokio::spawn(async move {
                let _ = server.serve_token(tcp, token, c).await;
            });
        }

        self.logf(&format!(
            "daemon {} listening on {} and {}",
            wm_api::VERSION,
            socket.display(),
            addr
        ));
        let res = self.server.serve(ln, serve_cancel).await;
        {
            let o = self.ops.clone();
            let _ = tokio::task::spawn_blocking(move || o.runner_stop_all()).await;
        }
        // Stopping the apps may have written (sessions, diagnostics): fold the
        // write-ahead log into the main file before the process goes away.
        {
            let db = self.ops.db.clone();
            match tokio::task::spawn_blocking(move || db.checkpoint()).await {
                Ok(Ok(())) => {}
                Ok(Err(e)) => self.logf(&format!("final checkpoint failed: {e}")),
                Err(e) => self.logf(&format!("final checkpoint failed: {e}")),
            }
        }
        self.server.close();
        let _ = std::fs::remove_file(self.endpoint_path());
        self.logf("daemon stopped");
        res
    }

    /// Cancels once nothing is running, no client is connected, and no client
    /// has spoken for the idle limit.
    async fn watch_idle(self: Arc<Self>, cancel: CancellationToken) {
        let mut tick = tokio::time::interval(self.idle_tick);
        tick.tick().await;
        loop {
            tokio::select! {
                _ = cancel.cancelled() => return,
                _ = tick.tick() => {}
            }
            let me = self.clone();
            let running = tokio::task::spawn_blocking(move || me.has_running_apps())
                .await
                .unwrap_or(false);
            if running {
                self.shared.touch();
                continue;
            }
            // A connected client (the desktop app, say) needs the server even
            // while nothing runs, so it counts as activity.
            if self.server.client_count() > 0 {
                self.shared.touch();
                continue;
            }
            let idle = self.shared.last.lock().unwrap().elapsed();
            if idle >= *self.idle_exit.lock().unwrap() {
                self.logf(&format!("idle for {idle:?} with nothing running, exiting"));
                cancel.cancel();
                return;
            }
        }
    }

    /// Copies the write-ahead log into the main database file once writes
    /// pause for a tick (or every `CHECKPOINT_MAX_DELAY` under constant
    /// writes), so the main file is current whenever the daemon is idle.
    async fn checkpoint_when_quiet(self: Arc<Self>, cancel: CancellationToken) {
        let mut tick = tokio::time::interval(CHECKPOINT_TICK);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        tick.tick().await;
        loop {
            tokio::select! {
                _ = cancel.cancelled() => return,
                _ = tick.tick() => {}
            }
            let db = self.ops.db.clone();
            if let Ok(Err(e)) = tokio::task::spawn_blocking(move || db.checkpoint_tick()).await {
                self.logf(&format!("checkpoint failed: {e}"));
            }
        }
    }

    fn has_running_apps(&self) -> bool {
        let Ok(workspaces) = self.ops.db.with(|q| q.list_workspaces_t()) else {
            return false;
        };
        for ws in workspaces {
            let Ok(apps) = self.ops.db.with(|q| q.list_apps_by_workspace_t(ws.id)) else {
                continue;
            };
            if apps.iter().any(|a| self.ops.runner_status(a.id).running) {
                return true;
            }
        }
        false
    }

    /// Writes to the daemon log file when one is open.
    fn logf(&self, msg: &str) {
        if let Some(l) = &self.logger {
            let line = format!("{} {}\n", rfc3339_now(), msg);
            let _ = l.lock().unwrap().write_all(line.as_bytes());
        }
    }
}

fn now_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn rfc3339_now() -> String {
    let secs = now_millis() / 1000;
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Civil-from-days (Howard Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

/// Parses a Go-style duration ("2m", "30s", "1h30m", "500ms").
pub(crate) fn parse_duration(s: &str) -> Option<Duration> {
    let mut total = 0f64;
    let mut num = String::new();
    let mut chars = s.trim().chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_ascii_digit() || c == '.' {
            num.push(c);
            continue;
        }
        let mut unit = c.to_string();
        while let Some(n) = chars.peek() {
            if n.is_ascii_alphabetic() {
                unit.push(*n);
                chars.next();
            } else {
                break;
            }
        }
        let v: f64 = num.parse().ok()?;
        num.clear();
        total += v * match unit.as_str() {
            "ns" => 1e-9,
            "us" | "µs" => 1e-6,
            "ms" => 1e-3,
            "s" => 1.0,
            "m" => 60.0,
            "h" => 3600.0,
            _ => return None,
        };
    }
    if !num.is_empty() || total <= 0.0 {
        return None;
    }
    Some(Duration::from_secs_f64(total))
}

/// Keeps one daemon per data folder. A second daemon fails immediately instead
/// of fighting over the socket. The lock is released when the file is dropped.
pub fn acquire_lock(path: &Path) -> anyhow::Result<File> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let f = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    if f.try_lock().is_err() {
        anyhow::bail!("another workspace-manager daemon is already running for this data folder");
    }
    Ok(f)
}

/// The `daemon` mode: acquires the data folder, opens the database and serves
/// until stopped or idle.
pub fn run() -> anyhow::Result<()> {
    let dir = wm_api::data_dir();
    let _lock = acquire_lock(&wm_api::lock_path())?;
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("wmd.log"))?;
    let db = Arc::new(Db::open_in(&dir)?);
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let res = rt.block_on(async {
        let d = Daemon::new(db, Some(log)).map_err(anyhow::Error::msg)?;
        let cancel = CancellationToken::new();
        let c = cancel.clone();
        tokio::spawn(async move {
            let _ = tokio::signal::ctrl_c().await;
            c.cancel();
        });
        let socket = d.socket_path();
        let endpoint = d.endpoint_path();
        let res = d.run(cancel).await;
        // The listeners remove their files when dropped; this covers a run
        // that failed before or while they were set up.
        let _ = std::fs::remove_file(&socket);
        let _ = std::fs::remove_file(&endpoint);
        res.map_err(anyhow::Error::from)
    });
    shutdown_runtime(rt);
    res
}

/// How long a stopping daemon waits for in-flight blocking work.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(1);

/// Dropping a tokio runtime blocks until every `spawn_blocking` task has
/// returned, so one stuck task (a handler waiting on the database or a
/// subprocess, say) would keep a stopped daemon alive forever. Everything the
/// daemon owns is already cleaned up when this runs, so it waits a short grace
/// period and lets `main` return: threads that are still blocked (the Windows
/// AF_UNIX bridge threads, runner threads) die with the process.
pub(crate) fn shutdown_runtime(rt: tokio::runtime::Runtime) {
    rt.shutdown_timeout(SHUTDOWN_GRACE);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shutdown_does_not_wait_for_stuck_blocking_tasks() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        rt.block_on(async {
            tokio::task::spawn_blocking(move || {
                let _ = rx.recv();
            });
        });
        let start = Instant::now();
        shutdown_runtime(rt);
        assert!(start.elapsed() < SHUTDOWN_GRACE + Duration::from_secs(2));
        drop(tx);
    }
}
