//! `StoreError` (port of `StoreError` in `SnippetStore.swift`) and the mapping from SQLite errors.

use crate::lock::DatabaseMaintenanceLock;
use std::fmt;

pub(crate) const SQLITE_ERROR: i32 = 1;
pub(crate) const SQLITE_BUSY: i32 = 5;
pub(crate) const SQLITE_LOCKED: i32 = 6;
pub(crate) const SQLITE_CORRUPT: i32 = 11;
pub(crate) const SQLITE_CANTOPEN: i32 = 14;
pub(crate) const SQLITE_TOOBIG: i32 = 18;
pub(crate) const SQLITE_CONSTRAINT: i32 = 19;
pub(crate) const SQLITE_MISUSE: i32 = 21;
pub(crate) const SQLITE_NOTADB: i32 = 26;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreError {
    Corrupt(String),
    NewerSchema { found: i64, supported: i64 },
    NotFound(String),
    Conflict(String),
    Invalid(String),
    Sqlite { code: i32, message: String },
}

pub type Result<T> = std::result::Result<T, StoreError>;

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StoreError::Corrupt(m) => write!(f, "database is corrupt: {m}"),
            StoreError::NewerSchema { found, supported } => write!(
                f,
                "database schema v{found} is newer than this build supports (v{supported})"
            ),
            StoreError::NotFound(m) => write!(f, "not found: {m}"),
            StoreError::Conflict(m) => write!(f, "conflict: {m}"),
            StoreError::Invalid(m) => write!(f, "invalid: {m}"),
            StoreError::Sqlite { code, message } => write!(f, "SQLite error {code}: {message}"),
        }
    }
}

impl std::error::Error for StoreError {}

impl StoreError {
    /// Another process holds the maintenance lock, or SQLite is busy or locked: the same file can open fine moments
    /// later, so a reader must not remember it as "already tried" (the agent's reload stamp).
    pub fn is_transient(&self) -> bool {
        match self {
            StoreError::Conflict(m) => m == DatabaseMaintenanceLock::BUSY_MESSAGE,
            StoreError::Sqlite { code, .. } => {
                code & 0xFF == SQLITE_BUSY || code & 0xFF == SQLITE_LOCKED
            }
            _ => false,
        }
    }
}

/// Extended result code and message of a rusqlite error (non-SQLite failures report SQLITE_ERROR).
pub(crate) fn sqlite_parts(e: &rusqlite::Error) -> (i32, String) {
    match e {
        rusqlite::Error::SqliteFailure(f, m) => {
            (f.extended_code, m.clone().unwrap_or_else(|| f.to_string()))
        }
        other => (SQLITE_ERROR, other.to_string()),
    }
}

/// `mapError`: corruption and constraint failures get their own cases.
pub(crate) fn map_sqlite(e: rusqlite::Error) -> StoreError {
    let (code, m) = sqlite_parts(&e);
    map_code(code, m)
}

pub(crate) fn map_code(code: i32, m: String) -> StoreError {
    match code & 0xFF {
        SQLITE_CORRUPT | SQLITE_NOTADB => StoreError::Corrupt(m),
        SQLITE_CONSTRAINT => StoreError::Conflict(m),
        _ => StoreError::Sqlite { code, message: m },
    }
}

/// The error unmapped (`StoreError.sqlite(code:message:)` built directly in Swift).
pub(crate) fn raw_sqlite(e: rusqlite::Error) -> StoreError {
    let (code, message) = sqlite_parts(&e);
    StoreError::Sqlite { code, message }
}
