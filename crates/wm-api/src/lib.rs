//! The contract between the daemon and its clients (port of `shared/api`):
//! the method registry, events, handshake types, error model, payloads
//! (`types`) and pure helpers (`util`, port of `shared/api/lib`).

pub mod core;
pub mod events;
pub mod methods;
pub mod types;
pub mod util;

pub use crate::core::*;
pub use events::*;
pub use methods::*;
