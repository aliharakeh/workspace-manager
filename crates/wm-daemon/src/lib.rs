//! The background server (port of `daemon/`, `daemon/ops`, `daemon/handlers`):
//! it owns the database, the runner and the blueprints and serves the API over
//! a local socket and a loopback TCP endpoint.
//!
//! * [`ops`]: every operation, with validation and `dataChanged` announcements.
//! * [`handlers`]: one handler per API method, applying the client-kind rules.
//! * `daemon`: lifecycle (lock, listeners, idle exit, stop).

pub mod handlers;
pub mod ops;

mod lifecycle;
pub use lifecycle::{Daemon, IDLE_EXIT, acquire_lock, run};
