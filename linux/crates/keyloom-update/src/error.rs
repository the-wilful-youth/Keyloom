use chrono::{DateTime, Utc};

/// Port of `UpdateError`. `Cancelled` and `Io` replace Swift's `CancellationError` and `POSIXError`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum UpdateError {
    /// Placeholder key: updates are unverifiable, offer the releases page only.
    #[error("no update public key in this build")]
    NoPublicKey,
    #[error("invalid update public key")]
    InvalidPublicKey,
    #[error("invalid signature encoding")]
    InvalidSignatureEncoding,
    /// Tampered manifest or wrong key.
    #[error("bad signature")]
    BadSignature,
    #[error("malformed manifest: {0}")]
    MalformedManifest(String),
    #[error("insecure URL")]
    InsecureUrl,
    #[error("invalid version \"{0}\"")]
    InvalidVersion(String),
    #[error("size mismatch (expected {expected}, got {actual})")]
    SizeMismatch { expected: i64, actual: i64 },
    #[error("hash mismatch (expected {expected}, got {actual})")]
    HashMismatch { expected: String, actual: String },
    /// Signed, but past its `expiresAt`.
    #[error("manifest expired at {0}")]
    Expired(DateTime<Utc>),
    /// Signed, but older than a manifest accepted before (replay/rollback).
    #[error("stale manifest")]
    StaleManifest,
    /// More bytes arrived than allowed; the transfer was aborted.
    #[error("more than {limit} bytes")]
    TooLarge { limit: i64 },
    #[error("cancelled")]
    Cancelled,
    #[error("{1}")]
    Io(std::io::ErrorKind, String),
}

impl From<std::io::Error> for UpdateError {
    fn from(e: std::io::Error) -> Self {
        UpdateError::Io(e.kind(), e.to_string())
    }
}
