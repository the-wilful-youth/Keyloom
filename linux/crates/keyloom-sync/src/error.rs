//! Errors, limits and device-id rules (port of the top of `SyncCrypto.swift`).

use std::fmt;

use crate::crypto::RecoveryCodeError;

/// Every sync failure. `Display` is the user-facing message, worded as on macOS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncError {
    NoKeys,
    BadMagic,
    UnsupportedVersion(u8),
    WrongKind,
    UnknownKey(u32),
    AuthenticationFailed,
    Oversize,
    Malformed(String),
    InvalidDeviceId(String),
    DeviceMismatch {
        expected: String,
        found: String,
    },
    SequenceMismatch {
        expected: i64,
        found: i64,
    },
    /// A bundle at or below the last applied sequence was offered for application.
    Replay {
        device_id: String,
        sequence: i64,
        last_applied: i64,
    },
    /// The next bundle starts after what was applied: an earlier bundle hasn't arrived yet.
    Gap {
        device_id: String,
        last_applied: i64,
        bundle_previous: i64,
    },
    /// An authentic but older manifest (or a peer re-exporting): state is not rolled back.
    ManifestRollback {
        device_id: String,
        manifest: i64,
        last_applied: i64,
    },
    /// A bundle sealed with an older key epoch than the device already uses: written by a removed device.
    RetiredKey {
        device_id: String,
        key_id: u32,
        peer_epoch: u32,
    },
    KeyIdCollision(u32),
    Transport(String),
    Database(String),
    /// Secret Service or the secrets file failed. macOS carries a numeric `OSStatus` here; Linux has a message.
    KeyStore(String),
    /// The key file was locked with a new password on another device.
    PasswordRequired,
    WrongPassword,
    PasswordTooShort(usize),
    /// The location holds devices from before sync passwords and no key file.
    PasswordNotSet,
    /// A recovery code (sealed in the key file) didn't decode. Swift throws `RecoveryCodeError` untyped; Rust wraps it.
    InvalidRecoveryCode(RecoveryCodeError),
}

impl fmt::Display for SyncError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use SyncError::*;
        match self {
            NoKeys => write!(
                f,
                "Sync isn't set up on this device. Turn sync off, then set it up again with your sync password."
            ),
            BadMagic => write!(f, "Not a Keyloom sync file."),
            UnsupportedVersion(v) => write!(f, "Unsupported sync format version {v}."),
            WrongKind => write!(f, "Unexpected sync file type."),
            UnknownKey(id) => write!(
                f,
                "Encrypted with a newer key ({id}). Enter your sync password in Settings → Sync."
            ),
            AuthenticationFailed => write!(
                f,
                "Authentication failed: wrong key or the file was modified."
            ),
            Oversize => write!(f, "Sync file exceeds the size or record limit."),
            Malformed(why) => write!(f, "Malformed sync file: {why}."),
            InvalidDeviceId(id) => write!(f, "Invalid device identifier \"{id}\"."),
            DeviceMismatch { expected, found } => {
                write!(
                    f,
                    "File claims device {found} but sits in {expected}'s folder."
                )
            }
            SequenceMismatch { expected, found } => write!(
                f,
                "File name says sequence {expected} but the file says {found}."
            ),
            Replay {
                device_id,
                sequence,
                last_applied,
            } => write!(
                f,
                "Replayed bundle {sequence} from {device_id} (already applied {last_applied})."
            ),
            Gap {
                device_id,
                last_applied,
                bundle_previous,
            } => write!(
                f,
                "Waiting for bundles {}…{bundle_previous} from {device_id}.",
                last_applied + 1
            ),
            ManifestRollback {
                device_id,
                manifest,
                last_applied,
            } => write!(
                f,
                "Manifest of {device_id} went back to {manifest} (applied {last_applied})."
            ),
            RetiredKey {
                device_id,
                key_id,
                peer_epoch,
            } => write!(
                f,
                "Bundle in {device_id}'s folder uses retired key {key_id} (it already uses {peer_epoch}): likely a removed device."
            ),
            KeyIdCollision(id) => write!(
                f,
                "This device's key {id} belongs to another sync group. Turn sync off, then set it up again with your sync password."
            ),
            Transport(why) => write!(f, "Sync folder error: {why}."),
            Database(why) => write!(f, "Database error: {why}."),
            KeyStore(why) => write!(f, "Keyring error: {why}."),
            PasswordRequired => write!(
                f,
                "The sync password was changed on another device. Enter the new one in Settings → Sync."
            ),
            WrongPassword => write!(
                f,
                "That isn't the sync password for this location. If sync is set up on another device, enter the password you chose there."
            ),
            PasswordTooShort(n) => {
                write!(f, "Use at least {n} characters for the sync password.")
            }
            PasswordNotSet => write!(
                f,
                "This location is used by a device that has no sync password yet. On that device, choose Settings → Sync → Set Sync Password, then try again."
            ),
            InvalidRecoveryCode(e) => write!(f, "The sync key is invalid ({e:?})."),
        }
    }
}

impl std::error::Error for SyncError {}

impl From<RecoveryCodeError> for SyncError {
    fn from(e: RecoveryCodeError) -> Self {
        SyncError::InvalidRecoveryCode(e)
    }
}

/// Per-file and per-run bounds; files in a sync location are hostile input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyncLimits {
    pub max_envelope_bytes: usize,
    pub max_plaintext_bytes: usize,
    pub max_records_per_bundle: usize,
    pub max_bundles_pushed_per_run: usize,
    pub max_bundles_pulled_per_run: usize,
}

impl Default for SyncLimits {
    fn default() -> Self {
        SyncLimits {
            max_envelope_bytes: 8 << 20,
            max_plaintext_bytes: 8 << 20,
            max_records_per_bundle: 10_000,
            max_bundles_pushed_per_run: 16,
            max_bundles_pulled_per_run: 64,
        }
    }
}

/// Device identifiers become folder names, so they are restricted (no path separators, no dot files).
pub fn is_valid_sync_device_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
        && !id.starts_with('-')
}
