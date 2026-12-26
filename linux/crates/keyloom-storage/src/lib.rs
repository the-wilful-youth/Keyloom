//! SQLite snippet store, variables, counters, backups and sync records: port of `macos/Sources/KeyloomStorage`.
//!
//! The schema and migrations are the macOS ones, so backups and the sync record format move between platforms.
//! Files are owner-only (0600 files, 0700 directories); every read-write connection holds the shared maintenance lock
//! (`DatabaseMaintenanceLock`); a test-isolation marker (`TestIsolation`) redirects every process to a disposable
//! database, failing closed.

pub mod apple_json;
mod data;
mod error;
mod isolation;
mod lock;
mod migrations;
mod notify;
mod owner_only;
mod paths;
mod restore;
mod rules;
mod store;
mod sync;
mod sync_types;

#[cfg(test)]
mod tests;

pub use data::{ExcludedApp, VariableEntry};
pub use error::{Result, StoreError};
pub use isolation::{Latch, Refusal, Resolution, TestIsolation};
pub use lock::{DatabaseMaintenanceLock, LockMode};
pub use notify::ChangeNotification;
pub use owner_only::{Failure as OwnerOnlyFailure, OwnerOnlyFile, create_private_dirs};
pub use restore::BackupInfo;
pub use rules::is_valid_template_name;
pub use store::{
    AdoptReport, FileStamp, IndexEntry, OpenMode, SalvageExtras, SnippetCounts, SnippetStore,
    StoreOptions,
};
pub use sync::payload;
pub use sync_types::{
    APPLE_REFERENCE_OFFSET, SyncApplyResult, SyncConflict, SyncConflictResolution, SyncPeer,
    SyncRecord, SyncRecordKind, apple_seconds, from_apple_seconds,
};

use uuid::Uuid;

/// Upper-case hyphenated form, as Swift's `UUID.uuidString` (stored, hashed and compared in this form).
pub(crate) fn uuid_string(id: &Uuid) -> String {
    id.hyphenated()
        .encode_upper(&mut Uuid::encode_buffer())
        .to_string()
}

/// Swift's `UUID(uuidString:)`: only the 36-character hyphenated form (any case); `uuid::Uuid::parse_str` would also
/// accept simple, braced and URN forms, which would turn a 32-hex-digit shortcut into an id lookup.
pub(crate) fn parse_uuid(s: &str) -> Option<Uuid> {
    let b = s.as_bytes();
    if b.len() != 36 || [8, 13, 18, 23].iter().any(|&i| b[i] != b'-') {
        return None;
    }
    Uuid::parse_str(s).ok()
}
