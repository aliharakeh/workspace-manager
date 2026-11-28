//! The daemon's SQLite layer (port of `daemon/db`).
//!
//! * [`Db`]: opens the database of a data folder (schema, upgrades, seed under
//!   the migration lock) and hands out [`Q`].
//! * [`Q`]: every query (`queries.rs`, the sqlc port) and repo operation
//!   (`repo/`, the Go `*T` methods) over a connection or a transaction.
//!   `db.with(|q| ...)` for single statements, `db.tx(|q| ...)` for a
//!   transaction, `q.atomic(|q| ...)` for a nested one.
//! * [`logos`]: workspace logo files.
//!
//! The connection is synchronous: call it from `spawn_blocking`.

mod db;
mod error;
mod gojson;
pub mod lock;
pub mod logos;
pub mod models;
pub mod queries;
pub mod repo;
pub mod schema;
pub mod seed;

pub use db::{DB_FILE, Db, Q, bool_int, db_path};
pub use error::{Error, Result};
pub use repo::config_copy::has_any_part;
pub use repo::env_vars::{
    decode_env_options, env_store, env_store_value, env_var_from, normalize_env_options,
};
pub use repo::misc::normalize_flags;
pub use repo::run_configs::{RunSaveInput, default_mode, default_run_name};

#[cfg(test)]
mod tests;
