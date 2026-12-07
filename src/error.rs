//! Error types and crate-wide result alias for `munchrs`.

use std::fmt;

/// Result type for `munchrs` operations.
pub type Result<T = ()> = std::result::Result<T, Error>;

/// Errors returned by `munchrs`.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// Target repository identifier or working directory was not found.
    RepoNotFound(String),
    /// Repository has not been indexed yet.
    NotIndexed(String),
    /// Requested symbol ID was not found in the index.
    SymbolNotFound(String),
    /// Requested file path is missing, invalid, or escapes the repo root.
    InvalidPath(String),
    /// Invalid user argument or range syntax.
    InvalidInput(String),
    /// Tree-sitter parsing error.
    Parse(String),
    /// SQLite or index storage failure.
    Storage(String),
    /// TOON serialization failure.
    Toon(toon_format::ToonError),
    /// JSON serialization failure.
    Json(serde_json::Error),
    /// Filesystem I/O failure.
    Io(std::io::Error),
}

impl Error {
    /// Returns the CLI exit code for this error.
    ///
    /// Returns `2` for not-found or invalid-input errors and `1` for runtime
    /// failures.
    pub const fn exit_code(&self) -> u8 {
        match self {
            Self::RepoNotFound(_)
            | Self::NotIndexed(_)
            | Self::SymbolNotFound(_)
            | Self::InvalidPath(_)
            | Self::InvalidInput(_) => 2,
            Self::Parse(_) | Self::Storage(_) | Self::Toon(_) | Self::Json(_) | Self::Io(_) => 1,
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Toon(err) => Some(err),
            Self::Json(err) => Some(err),
            Self::Io(err) => Some(err),
            Self::RepoNotFound(_)
            | Self::NotIndexed(_)
            | Self::SymbolNotFound(_)
            | Self::InvalidPath(_)
            | Self::InvalidInput(_)
            | Self::Parse(_)
            | Self::Storage(_) => None,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RepoNotFound(repo) => write!(f, "repository not found: {repo}"),
            Self::NotIndexed(repo) => write!(f, "repository not indexed: {repo}"),
            Self::SymbolNotFound(id) => write!(f, "symbol not found: {id}"),
            Self::InvalidPath(path) => write!(f, "invalid path: {path}"),
            Self::InvalidInput(msg) => write!(f, "invalid input: {msg}"),
            Self::Parse(msg) => write!(f, "parse error: {msg}"),
            Self::Storage(msg) => write!(f, "storage error: {msg}"),
            Self::Toon(err) => write!(f, "toon encoding error: {err}"),
            Self::Json(err) => write!(f, "json serialization error: {err}"),
            Self::Io(err) => write!(f, "io error: {err}"),
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err)
    }
}

impl From<serde_json::Error> for Error {
    fn from(err: serde_json::Error) -> Self {
        Self::Json(err)
    }
}

impl From<toon_format::ToonError> for Error {
    fn from(err: toon_format::ToonError) -> Self {
        Self::Toon(err)
    }
}

impl From<rusqlite::Error> for Error {
    fn from(err: rusqlite::Error) -> Self {
        Self::Storage(err.to_string())
    }
}
