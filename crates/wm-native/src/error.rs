use std::io;

/// Errors carry the same messages the Go code produced.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Msg(String),
    #[error(transparent)]
    Io(#[from] io::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    pub(crate) fn msg(s: impl Into<String>) -> Self {
        Error::Msg(s.into())
    }
}
