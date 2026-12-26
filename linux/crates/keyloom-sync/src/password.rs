//! The sync password and the key file next to the synced files (port of `SyncPassword.swift`).
//! Format: docs/sync-format.md at the repository root, "Sync password and key file".

use std::fmt;

use serde::{Deserialize, Serialize};
use sha2::Sha256;
use unicode_normalization::UnicodeNormalization;
use unicode_segmentation::UnicodeSegmentation;

use crate::crypto::{SyncKeyring, aes_open, aes_seal, random_bytes};
use crate::error::SyncError;
use crate::transport::SyncTransport;

/// The key derived from the sync password, kept on each device with its keyring so the password is typed only once.
/// It opens the key file; on its own it can't decrypt synced data. Never logged (`Debug` hides the key).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncPasswordKey {
    #[serde(with = "crate::serde_util::base64_bytes")]
    pub salt: Vec<u8>,
    pub iterations: u32,
    #[serde(with = "crate::serde_util::base64_bytes")]
    pub(crate) key: Vec<u8>,
}

impl fmt::Debug for SyncPasswordKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SyncPasswordKey(iterations: {})", self.iterations)
    }
}

/// Where the group's key file lives: next to the synced files (folder root, or the account's app folder).
pub trait SyncKeyFileStorage {
    fn read_key_file(&self) -> Result<Option<Vec<u8>>, SyncError>;
    fn write_key_file(&self, data: &[u8]) -> Result<(), SyncError>;
}

/// The key file's JSON, keys in sorted order as macOS writes them.
#[derive(Serialize, Deserialize)]
struct KeyFile {
    iterations: i64,
    kdf: String,
    #[serde(with = "crate::serde_util::base64_bytes")]
    salt: Vec<u8>,
    #[serde(with = "crate::serde_util::base64_bytes")]
    sealed: Vec<u8>,
    version: i64,
}

/// The sync password locks the group's key in a file stored next to the synced files, so a new device needs only the
/// location and the password. The storage provider never sees the password or the key.
pub struct SyncPassword;

impl SyncPassword {
    pub const MINIMUM_LENGTH: usize = 10;
    /// PBKDF2-HMAC-SHA256 rounds for a new password (OWASP 2023 guidance).
    pub const DEFAULT_ITERATIONS: u32 = 600_000;
    pub const ITERATION_RANGE: std::ops::RangeInclusive<u32> = 100_000..=10_000_000;
    const AAD: &'static [u8] = b"keyloom.sync-key.v1";

    /// At least ten characters (extended grapheme clusters, as Swift counts).
    pub fn validate(password: &str) -> Result<(), SyncError> {
        if password.graphemes(true).count() < Self::MINIMUM_LENGTH {
            return Err(SyncError::PasswordTooShort(Self::MINIMUM_LENGTH));
        }
        Ok(())
    }

    /// NFC first, so the same password typed on another system derives the same key.
    pub fn derive(password: &str, salt: &[u8], iterations: u32) -> SyncPasswordKey {
        let normalized: String = password.nfc().collect();
        let mut out = [0u8; 32];
        pbkdf2::pbkdf2_hmac::<Sha256>(normalized.as_bytes(), salt, iterations, &mut out);
        SyncPasswordKey {
            salt: salt.to_vec(),
            iterations,
            key: out.to_vec(),
        }
    }

    /// A new password gets a fresh random 16-byte salt.
    pub(crate) fn new_key(password: &str, iterations: u32) -> Result<SyncPasswordKey, SyncError> {
        Self::validate(password)?;
        Ok(Self::derive(password, &random_bytes(16), iterations))
    }

    /// The file's content: the group's current recovery code (internal; never shown), sealed with AES-256-GCM.
    pub fn seal(code: &str, key: &SyncPasswordKey) -> Result<Vec<u8>, SyncError> {
        let key_bytes: [u8; 32] = key
            .key
            .as_slice()
            .try_into()
            .map_err(|_| SyncError::Malformed("sync password key".into()))?;
        let file = KeyFile {
            iterations: i64::from(key.iterations),
            kdf: "pbkdf2-sha256".into(),
            salt: key.salt.clone(),
            sealed: aes_seal(&key_bytes, code.as_bytes(), Self::AAD),
            version: 1,
        };
        serde_json::to_vec(&file).map_err(|e| SyncError::Malformed(e.to_string()))
    }

    /// The file is hostile input: bounded size and round count, so it can't make a device spin.
    fn parse(data: &[u8]) -> Result<KeyFile, SyncError> {
        let malformed = || SyncError::Malformed("sync key file".into());
        if data.len() > 4096 {
            return Err(malformed());
        }
        let f: KeyFile = serde_json::from_slice(data).map_err(|_| malformed())?;
        if f.version != 1 {
            return Err(SyncError::UnsupportedVersion(f.version.clamp(0, 255) as u8));
        }
        let iterations_ok =
            u32::try_from(f.iterations).is_ok_and(|i| Self::ITERATION_RANGE.contains(&i));
        if f.kdf != "pbkdf2-sha256"
            || !iterations_ok
            || !(16..=64).contains(&f.salt.len())
            || f.sealed.len() < 28 + 1
        {
            return Err(malformed());
        }
        Ok(f)
    }

    /// With a typed password: the group's code and the key to keep on this device.
    pub fn open_with_password(
        data: &[u8],
        password: &str,
    ) -> Result<(String, SyncPasswordKey), SyncError> {
        let f = Self::parse(data)?;
        let key = Self::derive(password, &f.salt, f.iterations as u32);
        let code = Self::open_file(&f, &key.key).ok_or(SyncError::WrongPassword)?;
        Ok((code, key))
    }

    /// With the key this device kept: None once the password was changed elsewhere (or the file doesn't open).
    pub fn open_with_key(data: &[u8], key: &SyncPasswordKey) -> Result<Option<String>, SyncError> {
        let f = Self::parse(data)?;
        Ok(if f.salt == key.salt {
            Self::open_file(&f, &key.key)
        } else {
            None
        })
    }

    fn open_file(f: &KeyFile, key: &[u8]) -> Option<String> {
        let key: [u8; 32] = key.try_into().ok()?;
        let plain = aes_open(&key, &f.sealed, Self::AAD)?;
        String::from_utf8(plain).ok()
    }

    // MARK: Operations (the caller saves the returned keyring)

    /// Setting up sync on this device. With a key file: joins with the password. Without one: starts a new group and
    /// writes its key file. The bool tells which (true = joined).
    pub fn connect<S: SyncKeyFileStorage + SyncTransport + ?Sized>(
        storage: &S,
        existing: Option<&SyncKeyring>,
        password: &str,
        iterations: u32,
    ) -> Result<(SyncKeyring, bool), SyncError> {
        if let Some(data) = storage.read_key_file()? {
            let (code, key) = Self::open_with_password(&data, password)?;
            return Ok((Self::joining(existing, &code, key)?, true));
        }
        // Device folders without a key file: a group from before sync passwords. Starting a new one would split it.
        if !storage.device_ids()?.is_empty() {
            return Err(SyncError::PasswordNotSet);
        }
        // shortcut: two devices starting on an empty location at the same moment both write a key file; the later one
        // wins and the other is asked for the password on its next run.
        let mut keyring = SyncKeyring::generate();
        let key = Self::new_key(password, iterations)?;
        storage.write_key_file(&Self::seal(&keyring.recovery_code(), &key)?)?;
        keyring.password = Some(key);
        Ok((keyring, false))
    }

    /// After the password was changed on another device.
    pub fn unlock<S: SyncKeyFileStorage + ?Sized>(
        storage: &S,
        existing: Option<&SyncKeyring>,
        password: &str,
    ) -> Result<SyncKeyring, SyncError> {
        let data = storage.read_key_file()?.ok_or(SyncError::PasswordNotSet)?;
        let (code, key) = Self::open_with_password(&data, password)?;
        Self::joining(existing, &code, key)
    }

    /// A new password, also the way back from a forgotten one: any device that still syncs can set it. The group's key
    /// is replaced too, so a removed device, or one that only knew the old password, can't read new changes.
    pub fn change<S: SyncKeyFileStorage + ?Sized>(
        storage: &S,
        keyring: &SyncKeyring,
        password: &str,
        iterations: u32,
    ) -> Result<SyncKeyring, SyncError> {
        let mut next = keyring.rotated();
        let key = Self::new_key(password, iterations)?;
        // Before the caller saves: a failed write changes nothing.
        storage.write_key_file(&Self::seal(&next.recovery_code(), &key)?)?;
        next.password = Some(key);
        Ok(next)
    }

    pub(crate) fn joining(
        existing: Option<&SyncKeyring>,
        code: &str,
        key: SyncPasswordKey,
    ) -> Result<SyncKeyring, SyncError> {
        // A key left from another group (sync was off) mustn't block joining this one.
        let mut keyring = match existing.and_then(|k| k.adopting(code).ok()) {
            Some(k) => k,
            None => SyncKeyring::from_recovery_code(code)?,
        };
        keyring.password = Some(key);
        Ok(keyring)
    }
}
