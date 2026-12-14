//! Local transports: AF_UNIX sockets (on every platform) and loopback TCP.
//!
//! tokio has no AF_UNIX on Windows. There the socket goes through
//! `uds_windows` (blocking std-style API). Each accepted or dialed connection
//! gets a reader thread and a writer thread bridged to a
//! `tokio::io::duplex` pipe, so the rest of the crate sees one
//! `AsyncRead + AsyncWrite` type on every platform. Two threads per
//! connection is fine for a local daemon with a handful of clients.

use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::{TcpListener, TcpStream};
use wm_api::Endpoint;

/// Any connected byte stream.
pub trait AsyncStream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> AsyncStream for T {}

/// A connected stream of either transport.
pub type Stream = Box<dyn AsyncStream>;

pub(crate) const DIAL_TIMEOUT: Duration = Duration::from_secs(5);

/// Connects to the AF_UNIX socket at `path`.
pub async fn connect_unix(path: &Path) -> io::Result<Stream> {
    let fut = connect_unix_inner(path.to_path_buf());
    match tokio::time::timeout(DIAL_TIMEOUT, fut).await {
        Ok(r) => r,
        Err(_) => Err(io::Error::new(io::ErrorKind::TimedOut, "dial timed out")),
    }
}

/// Connects to a loopback TCP endpoint (`127.0.0.1:port`).
pub async fn connect_tcp(addr: &str) -> io::Result<Stream> {
    connect_tcp_within(addr, DIAL_TIMEOUT).await
}

/// [`connect_tcp`] with its own timeout. On Windows a connect to a loopback
/// port nobody listens on is retried by the OS for about two seconds before
/// it is refused, so the auto-start loop uses a short limit for a stale
/// `wmd.endpoint` (a live daemon accepts in well under a millisecond).
pub(crate) async fn connect_tcp_within(addr: &str, limit: Duration) -> io::Result<Stream> {
    match tokio::time::timeout(limit, TcpStream::connect(addr)).await {
        Ok(Ok(s)) => {
            let _ = s.set_nodelay(true);
            Ok(Box::new(s))
        }
        Ok(Err(e)) => Err(e),
        Err(_) => Err(io::Error::new(io::ErrorKind::TimedOut, "dial timed out")),
    }
}

#[cfg(unix)]
async fn connect_unix_inner(path: PathBuf) -> io::Result<Stream> {
    Ok(Box::new(tokio::net::UnixStream::connect(path).await?))
}

#[cfg(windows)]
async fn connect_unix_inner(path: PathBuf) -> io::Result<Stream> {
    let handle = tokio::runtime::Handle::current();
    let sock = tokio::task::spawn_blocking(move || uds_windows::UnixStream::connect(path))
        .await
        .map_err(io::Error::other)??;
    Ok(Box::new(winuds::bridge(sock, handle)?))
}

/// A listening socket that yields [`Stream`]s.
pub struct LocalListener {
    inner: ListenerInner,
    unix_path: Option<PathBuf>,
}

enum ListenerInner {
    #[cfg(unix)]
    Unix(tokio::net::UnixListener),
    #[cfg(windows)]
    Windows(winuds::Listener),
    Tcp(TcpListener),
}

impl LocalListener {
    /// Accepts the next connection.
    pub async fn accept(&mut self) -> io::Result<Stream> {
        match &mut self.inner {
            #[cfg(unix)]
            ListenerInner::Unix(l) => Ok(Box::new(l.accept().await?.0)),
            #[cfg(windows)]
            ListenerInner::Windows(l) => l.accept().await,
            ListenerInner::Tcp(l) => {
                let s = l.accept().await?.0;
                let _ = s.set_nodelay(true);
                Ok(Box::new(s))
            }
        }
    }

    /// The address a TCP listener is bound to, or the socket path.
    pub fn local_addr(&self) -> String {
        match &self.inner {
            ListenerInner::Tcp(l) => l.local_addr().map(|a| a.to_string()).unwrap_or_default(),
            _ => self
                .unix_path
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
        }
    }
}

impl Drop for LocalListener {
    fn drop(&mut self) {
        // The data folder lock, not the socket file, prevents two servers, so
        // the owner removes its own socket file when it stops listening.
        #[cfg(windows)]
        if let ListenerInner::Windows(l) = &self.inner {
            // Wake the blocking accept thread while the socket file still exists.
            l.wake();
        }
        if let Some(p) = &self.unix_path {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// Opens the AF_UNIX socket at `path`. A stale socket file is removed first
/// (the data folder lock is what prevents two live servers). The file is
/// restricted to the current user on unix (mode 0600).
pub fn listen_local(path: &Path) -> io::Result<LocalListener> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    match std::fs::remove_file(path) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    #[cfg(unix)]
    let inner = {
        use std::os::unix::fs::PermissionsExt;
        let l = tokio::net::UnixListener::bind(path)?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        ListenerInner::Unix(l)
    };
    #[cfg(windows)]
    let inner = ListenerInner::Windows(winuds::Listener::bind(path)?);
    Ok(LocalListener {
        inner,
        unix_path: Some(path.to_path_buf()),
    })
}

/// The address and token of the daemon's loopback listener.
#[derive(Debug, Clone)]
pub struct TcpEndpoint {
    pub addr: String,
    pub token: String,
}

impl From<TcpEndpoint> for Endpoint {
    fn from(e: TcpEndpoint) -> Self {
        Endpoint {
            addr: e.addr,
            token: e.token,
        }
    }
}

/// Opens a loopback TCP listener on a free port and generates a fresh random
/// token (32 bytes, hex). Pass the token to `Server::serve_token` and publish
/// the pair with [`publish_endpoint`].
pub async fn listen_tcp() -> io::Result<(LocalListener, TcpEndpoint)> {
    let l = TcpListener::bind("127.0.0.1:0").await?;
    let addr = l.local_addr()?.to_string();
    let mut raw = [0u8; 32];
    getrandom::fill(&mut raw).map_err(|e| io::Error::other(e.to_string()))?;
    let token: String = raw.iter().map(|b| format!("{b:02x}")).collect();
    Ok((
        LocalListener {
            inner: ListenerInner::Tcp(l),
            unix_path: None,
        },
        TcpEndpoint { addr, token },
    ))
}

/// Writes `wmd.endpoint` atomically (temp file + rename), mode 0600 on unix.
/// On Windows the file inherits the data folder's ACL, which under
/// `%LOCALAPPDATA%` is limited to the current user (as with the Go daemon).
pub fn publish_endpoint(path: &Path, ep: &Endpoint) -> io::Result<()> {
    use std::io::Write;
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let body = serde_json::to_vec(ep).map_err(io::Error::other)?;
    {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(&tmp)?;
        f.write_all(&body)?;
    }
    std::fs::rename(&tmp, path)
}

/// Reads `wmd.endpoint`.
pub fn read_endpoint(path: &Path) -> io::Result<Endpoint> {
    let raw = std::fs::read(path)?;
    serde_json::from_slice(&raw).map_err(io::Error::other)
}

#[cfg(windows)]
mod winuds {
    use std::io::{Read, Write};
    use std::path::Path;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::{io, thread};

    use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};
    use tokio::runtime::Handle;
    use tokio::sync::mpsc;
    use uds_windows::{UnixListener, UnixStream};

    use super::Stream;

    /// Per-thread copy buffer: a terminal burst moves in few syscalls.
    const BUF: usize = 64 * 1024;
    /// Capacity of the in-process pipe between the threads and the runtime.
    const PIPE: usize = 256 * 1024;

    /// Bridges a blocking socket to an async duplex pipe with two threads.
    pub fn bridge(sock: UnixStream, handle: Handle) -> io::Result<DuplexStream> {
        let (app, pipe) = tokio::io::duplex(PIPE);
        let (mut pipe_r, mut pipe_w) = tokio::io::split(pipe);
        let mut rsock = sock.try_clone()?;
        let mut wsock = sock;

        let h = handle.clone();
        thread::spawn(move || {
            let mut buf = vec![0u8; BUF];
            loop {
                match rsock.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if h.block_on(pipe_w.write_all(&buf[..n])).is_err() {
                            break;
                        }
                    }
                }
            }
            let _ = h.block_on(pipe_w.shutdown());
        });
        thread::spawn(move || {
            let mut buf = vec![0u8; BUF];
            loop {
                match handle.block_on(pipe_r.read(&mut buf)) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if wsock.write_all(&buf[..n]).is_err() {
                            break;
                        }
                    }
                }
            }
            // Unblocks the reader thread and tells the peer we are done.
            let _ = wsock.shutdown(std::net::Shutdown::Both);
        });
        Ok(app)
    }

    pub struct Listener {
        rx: mpsc::UnboundedReceiver<io::Result<Stream>>,
        stop: Arc<AtomicBool>,
        path: std::path::PathBuf,
    }

    impl Listener {
        pub fn bind(path: &Path) -> io::Result<Self> {
            let l = UnixListener::bind(path)?;
            let handle = Handle::current();
            let (tx, rx) = mpsc::unbounded_channel();
            let stop = Arc::new(AtomicBool::new(false));
            let stop2 = stop.clone();
            thread::spawn(move || {
                loop {
                    let res = l.accept();
                    if stop2.load(Ordering::SeqCst) {
                        break;
                    }
                    let item = res.and_then(|(s, _)| {
                        bridge(s, handle.clone()).map(|d| Box::new(d) as Stream)
                    });
                    if tx.send(item).is_err() {
                        break;
                    }
                }
            });
            Ok(Self {
                rx,
                stop,
                path: path.to_path_buf(),
            })
        }

        pub async fn accept(&mut self) -> io::Result<Stream> {
            match self.rx.recv().await {
                Some(r) => r,
                None => Err(io::Error::new(io::ErrorKind::BrokenPipe, "listener closed")),
            }
        }
    }

    impl Listener {
        /// Stops the accept thread: flag it, then connect to unblock `accept`.
        pub fn wake(&self) {
            self.stop.store(true, Ordering::SeqCst);
            let _ = UnixStream::connect(&self.path);
        }
    }
}
