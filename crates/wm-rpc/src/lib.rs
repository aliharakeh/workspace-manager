//! The wire protocol between the daemon and its clients (port of
//! `shared/rpc` and `shared/client`).
//!
//! One JSON message per line over a local socket: `{id, method, params}` for a
//! request, `{id, result}` or `{id, error}` for its reply and `{event, data}`
//! for a pushed notification.
//!
//! * [`Server`] accepts connections, enforces the `hello` gate and the client
//!   kind rules, runs handlers concurrently and broadcasts events.
//! * [`Conn`] is the raw client connection (id correlation, event channel).
//! * [`Client`] dials, handshakes, and can auto-start the daemon.
//!
//! Local sockets are AF_UNIX on every platform. Windows has no AF_UNIX in tokio
//! or std, so there they go through `uds_windows` on dedicated threads bridged
//! to tokio (see [`transport`]).

pub mod client;
pub mod conn;
pub mod server;
pub mod transport;
pub mod wire;

pub use client::{Client, Options, StartFn, Subscription, Transport, start_daemon};
pub use conn::{Conn, RawEvent, RpcError};
pub use server::{
    BoxFuture, Ctx, Handler, HandlerFuture, HelloFn, PermitFn, Registerer, Server, default_hello,
    handler, permit_by_registry, typed,
};
pub use tokio_util::sync::CancellationToken;
pub use transport::{
    LocalListener, TcpEndpoint, listen_local, listen_tcp, publish_endpoint, read_endpoint,
};
pub use wire::{
    CODE_DOMAIN, CODE_INTERNAL, CODE_INVALID_PARAMS, CODE_METHOD_UNKNOWN, Message, WireError,
};
