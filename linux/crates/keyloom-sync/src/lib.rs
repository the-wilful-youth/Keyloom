//! End-to-end encrypted sync (port of `macos/Sources/KeyloomSync`): format v1 (docs/sync-format.md), the sync
//! password and key file, the folder transport, sync settings and the device key store.
//!
//! `SyncEngine` runs one sync pass over a `SyncDatabase` (implemented by `keyloom_storage::SnippetStore`), a
//! `SyncTransport` (the folder here; Google Drive and OneDrive in keyloom-cloud) and a `SyncKeyStore`. The record and
//! conflict types are keyloom-storage's, re-exported.

pub mod crypto;
pub mod engine;
pub mod error;
pub mod keystore;
pub mod password;
pub mod secrets;
mod serde_util;
pub mod settings;
pub mod transport;

pub use crypto::{
    EnvelopeKind, Epoch, RecoveryCodeError, SyncBundle, SyncEnvelope, SyncEnvelopeHeader,
    SyncKeyring, SyncManifest, SyncRecoveryCode,
};
pub use engine::{SyncDatabase, SyncEngine, SyncIssue, SyncRunResult, SyncStatus};
pub use error::{SyncError, SyncLimits, is_valid_sync_device_id};
pub use keyloom_storage::{
    SyncApplyResult, SyncConflict, SyncConflictResolution, SyncPeer, SyncRecord, SyncRecordKind,
};
pub use keystore::{
    FileKeyStore, InMemoryKeyStore, KeyStoreBackend, SecretServiceKeyStore, SyncKeyStore,
    system_key_store,
};
pub use password::{SyncKeyFileStorage, SyncPassword, SyncPasswordKey};
pub use secrets::{SecretFile, SecretServiceItem};
pub use settings::SyncSettings;
pub use transport::{ChangeHandler, FolderTransport, SyncTransport};

#[cfg(test)]
mod tests;
