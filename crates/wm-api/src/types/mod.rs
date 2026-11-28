//! JSON payloads (port of `shared/api/types`).
//!
//! Encoding rules shared by every struct here, matching Go's `encoding/json`:
//!
//! * field names are the Go json tags;
//! * `omitempty` becomes `skip_serializing_if` (zero value or `None`);
//! * pointer fields are `Option<T>` and serialize as `null` when `None`;
//! * a slice or map without `omitempty` always serializes (as `[]`/`{}` when
//!   empty; Go would write `null` for a nil one) and accepts `null` on input;
//! * every struct tolerates missing fields, as Go does (they take zero values).

mod compare;
mod diagnostics;
mod envprovider;
mod model;
mod notes;
mod shared;
mod workspaceio;
mod workspacerun;

pub use compare::*;
pub use diagnostics::*;
pub use envprovider::*;
pub use model::*;
pub use notes::*;
pub use shared::*;
pub use workspaceio::*;
pub use workspacerun::*;

use serde::{Deserialize, Deserializer};

/// `skip_serializing_if` for Go's `omitempty` on non-pointer values.
pub(crate) fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

/// Deserializes `null` as the default value (Go encodes nil slices and maps as
/// `null`).
pub(crate) fn null_default<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}
