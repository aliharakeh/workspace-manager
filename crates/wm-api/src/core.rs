//! Data folder, socket paths, handshake types and the error model (port of
//! `shared/api/types.go`).

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Build version the daemon reports in hello and clients send.
pub const VERSION: &str = match option_env!("WM_VERSION") {
    Some(v) => v,
    None => "dev",
};

/// Where the database, socket and endpoint live. `WM_DATA_DIR` overrides it.
pub fn data_dir() -> PathBuf {
    let env = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if let Some(d) = env("WM_DATA_DIR") {
        return d;
    }
    let home = env(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap_or_default();
    if cfg!(windows) {
        env("LOCALAPPDATA")
            .unwrap_or_else(|| home.join("AppData").join("Local"))
            .join("workspace-manager")
    } else if cfg!(target_os = "macos") {
        home.join("Library/Application Support/workspace-manager")
    } else {
        env("XDG_DATA_HOME")
            .unwrap_or_else(|| home.join(".local/share"))
            .join("workspace-manager")
    }
}

pub fn socket_path() -> PathBuf {
    data_dir().join("wmd.sock")
}
pub fn lock_path() -> PathBuf {
    data_dir().join("wmd.lock")
}
pub fn endpoint_path() -> PathBuf {
    data_dir().join("wmd.endpoint")
}

/// Error classification shared over the wire as `error.kind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Invalid,
    NotFound,
    Conflict,
    Unavailable,
    Failed,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Invalid => "invalid",
            Kind::NotFound => "not_found",
            Kind::Conflict => "conflict",
            Kind::Unavailable => "unavailable",
            Kind::Failed => "failed",
        }
    }
    /// Parses a wire kind; unknown or empty kinds are `Failed`.
    pub fn parse(s: &str) -> Kind {
        match s {
            "invalid" => Kind::Invalid,
            "not_found" => Kind::NotFound,
            "conflict" => Kind::Conflict,
            "unavailable" => Kind::Unavailable,
            _ => Kind::Failed,
        }
    }
}

/// A typed error. Handlers and ops return these.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct Error {
    pub kind: Kind,
    pub message: String,
}

impl Error {
    pub fn new(kind: Kind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }
    pub fn invalid(m: impl Into<String>) -> Self {
        Self::new(Kind::Invalid, m)
    }
    pub fn not_found(m: impl Into<String>) -> Self {
        Self::new(Kind::NotFound, m)
    }
    pub fn conflict(m: impl Into<String>) -> Self {
        Self::new(Kind::Conflict, m)
    }
    pub fn unavailable(m: impl Into<String>) -> Self {
        Self::new(Kind::Unavailable, m)
    }
    pub fn failed(m: impl Into<String>) -> Self {
        Self::new(Kind::Failed, m)
    }
}

/// `format!`-style constructor: `errf!(Invalid, "bad {}", x)`.
#[macro_export]
macro_rules! errf {
    ($kind:ident, $($arg:tt)*) => {
        $crate::Error::new($crate::Kind::$kind, format!($($arg)*))
    };
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// What hello returns.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ServerInfo {
    pub version: String,
    #[serde(rename = "startedAt")]
    pub started_at: i64,
    #[serde(rename = "dataDir")]
    pub data_dir: String,
    pub socket: String,
}

pub const CLIENT_GUI: &str = "gui";
pub const CLIENT_AGENT: &str = "agent";

/// Identifies a connecting client. `kind` is "agent" or "gui".
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ClientInfo {
    #[serde(default)]
    pub kind: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default)]
    pub version: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub token: String,
}

impl ClientInfo {
    /// Only an explicit "gui" is the GUI; anything else is an agent.
    pub fn is_gui(&self) -> bool {
        self.kind == CLIENT_GUI
    }
}

/// Content of `wmd.endpoint`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Endpoint {
    pub addr: String,
    pub token: String,
}
