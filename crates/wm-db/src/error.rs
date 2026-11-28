//! Errors of the database layer (port of `errors.go` and the plain
//! `fmt.Errorf` errors of the Go repo functions).

use std::fmt;

/// Everything `wm-db` can fail with.
///
/// Go returned plain errors from this package (kind `failed` on the wire) and
/// callers compared against `sql.ErrNoRows`; [`Error::is_no_rows`] and
/// [`Error::is_unique`] are the equivalents.
#[derive(Debug)]
pub enum Error {
    /// A user-facing message, like Go's `fmt.Errorf("App not found")`. Kind
    /// `failed` on the wire.
    Msg(String),
    /// A typed error from `wm-api` (the logo validators return `Invalid`).
    Api(wm_api::Error),
    Sqlite(rusqlite::Error),
    Io(std::io::Error),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

impl Error {
    pub fn msg(m: impl Into<String>) -> Self {
        Error::Msg(m.into())
    }

    /// `err == sql.ErrNoRows`: a `get_*` query found nothing.
    pub fn is_no_rows(&self) -> bool {
        matches!(self, Error::Sqlite(rusqlite::Error::QueryReturnedNoRows))
    }

    /// Port of `isUnique`: a UNIQUE constraint was violated.
    pub fn is_unique(&self) -> bool {
        self.to_string().contains("UNIQUE constraint failed")
    }

    /// Port of `UniqueErr`: replaces a unique violation with `message`.
    pub fn or_unique(self, message: &str) -> Error {
        if self.is_unique() {
            Error::Msg(message.to_string())
        } else {
            self
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Msg(m) => f.write_str(m),
            Error::Api(e) => f.write_str(&e.message),
            Error::Sqlite(e) => write!(f, "{e}"),
            Error::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Error::Sqlite(e)
    }
}
impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}
impl From<wm_api::Error> for Error {
    fn from(e: wm_api::Error) -> Self {
        Error::Api(e)
    }
}

/// Typed errors keep their kind; everything else is `failed`, as `api.KindOf`
/// does for untyped Go errors.
impl From<Error> for wm_api::Error {
    fn from(e: Error) -> Self {
        match e {
            Error::Api(e) => e,
            other => wm_api::Error::failed(other.to_string()),
        }
    }
}
