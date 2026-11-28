//! JSON text identical to Go's `json.Marshal` for the values stored in text
//! columns (options, blueprint commands, env provider config), so a database
//! written by either implementation is byte-for-byte alike.

use crate::error::{Error, Result};
use serde::Serialize;

/// Compact JSON with Go's HTML-safe escaping (`<`, `>`, `&`, U+2028, U+2029).
/// Those characters only occur inside strings in compact JSON, so a textual
/// replacement is exact.
pub fn to_string<T: Serialize + ?Sized>(v: &T) -> Result<String> {
    let s = serde_json::to_string(v).map_err(|e| Error::msg(e.to_string()))?;
    Ok(s.replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029"))
}
