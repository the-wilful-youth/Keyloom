//! Where this device keeps its sync keyring (port of `SyncKeyStore.swift`). macOS uses the login Keychain; Linux uses
//! the Secret Service (GNOME Keyring, KWallet) and, without one, an owner-only file. Tests use `InMemoryKeyStore`.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use keyloom_core::Paths;

use crate::crypto::SyncKeyring;
use crate::error::SyncError;
use crate::secrets::{SecretFile, SecretServiceItem};

pub trait SyncKeyStore: Send + Sync {
    fn load(&self) -> Result<Option<SyncKeyring>, SyncError>;
    fn save(&self, keyring: &SyncKeyring) -> Result<(), SyncError>;
    fn delete(&self) -> Result<(), SyncError>;
}

fn decode(data: &[u8]) -> Result<SyncKeyring, SyncError> {
    serde_json::from_slice(data).map_err(|_| SyncError::Malformed("stored keyring".into()))
}

fn encode(keyring: &SyncKeyring) -> Result<Vec<u8>, SyncError> {
    serde_json::to_vec(keyring).map_err(|e| SyncError::KeyStore(e.to_string()))
}

#[derive(Default)]
pub struct InMemoryKeyStore {
    keyring: Mutex<Option<SyncKeyring>>,
}

impl InMemoryKeyStore {
    pub fn new(keyring: Option<SyncKeyring>) -> Self {
        InMemoryKeyStore {
            keyring: Mutex::new(keyring),
        }
    }

    fn slot(&self) -> std::sync::MutexGuard<'_, Option<SyncKeyring>> {
        self.keyring.lock().unwrap_or_else(|p| p.into_inner())
    }
}

impl SyncKeyStore for InMemoryKeyStore {
    fn load(&self) -> Result<Option<SyncKeyring>, SyncError> {
        Ok(self.slot().clone())
    }

    fn save(&self, keyring: &SyncKeyring) -> Result<(), SyncError> {
        *self.slot() = Some(keyring.clone());
        Ok(())
    }

    fn delete(&self) -> Result<(), SyncError> {
        *self.slot() = None;
        Ok(())
    }
}

/// Fallback without a Secret Service (bare window managers): the keyring as JSON in a 0600 file inside a 0700
/// directory (`Paths::secrets()`). Weaker than a keyring daemon: anything running as this user can read it, so the
/// app shows a warning in Settings → Sync.
pub struct FileKeyStore {
    file: SecretFile,
}

impl FileKeyStore {
    pub const FILE_NAME: &'static str = "sync-keyring.json";
    const MAX_BYTES: u64 = 65_536;

    pub fn new(path: impl Into<PathBuf>) -> Self {
        FileKeyStore {
            file: SecretFile::new(path, Self::MAX_BYTES),
        }
    }

    pub fn in_secrets(paths: &Paths) -> Self {
        Self::new(paths.secrets().join(Self::FILE_NAME))
    }

    pub fn path(&self) -> &Path {
        self.file.path()
    }

    pub fn exists(&self) -> bool {
        self.file.exists()
    }
}

impl SyncKeyStore for FileKeyStore {
    fn load(&self) -> Result<Option<SyncKeyring>, SyncError> {
        self.file.load()?.map(|d| decode(&d)).transpose()
    }

    fn save(&self, keyring: &SyncKeyring) -> Result<(), SyncError> {
        self.file.save(&encode(keyring)?)
    }

    fn delete(&self) -> Result<(), SyncError> {
        self.file.delete()
    }
}

/// The Secret Service (org.freedesktop.secrets over the session D-Bus): one item in the default collection with
/// attributes `service = com.keyloom.sync`, `account = <account>` (the macOS Keychain item's service and account).
/// The keyring is the item's secret, as JSON, transferred with the DH-encrypted session; never logged. Unlocking a
/// locked collection may show the desktop's unlock prompt. Not exercised by tests (they never touch the real service).
pub struct SecretServiceKeyStore {
    pub account: String,
}

impl SecretServiceKeyStore {
    pub const SERVICE: &'static str = "com.keyloom.sync";
    const LABEL: &'static str = "Keyloom sync key";

    pub fn new(account: impl Into<String>) -> Self {
        SecretServiceKeyStore {
            account: account.into(),
        }
    }

    /// Whether a Secret Service answers on the session bus.
    pub fn is_available() -> bool {
        SecretServiceItem::is_available()
    }

    fn item(&self) -> SecretServiceItem {
        SecretServiceItem::new(Self::SERVICE, self.account.as_str(), Self::LABEL)
    }
}

impl Default for SecretServiceKeyStore {
    fn default() -> Self {
        Self::new("keyring")
    }
}

impl SyncKeyStore for SecretServiceKeyStore {
    fn load(&self) -> Result<Option<SyncKeyring>, SyncError> {
        self.item().load()?.map(|d| decode(&d)).transpose()
    }

    fn save(&self, keyring: &SyncKeyring) -> Result<(), SyncError> {
        self.item().save(&encode(keyring)?)
    }

    fn delete(&self) -> Result<(), SyncError> {
        self.item().delete()
    }
}

/// Which store `system_key_store` chose; `File` is shown as a warning in Settings → Sync.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyStoreBackend {
    SecretService,
    File,
}

/// The store the app and CLI use: the secrets file if one already exists (it was the fallback when sync was set up),
/// else the Secret Service when it answers, else the secrets file.
pub fn system_key_store(paths: &Paths) -> (Box<dyn SyncKeyStore>, KeyStoreBackend) {
    let file = FileKeyStore::in_secrets(paths);
    if !file.exists() && SecretServiceKeyStore::is_available() {
        return (
            Box::new(SecretServiceKeyStore::default()),
            KeyStoreBackend::SecretService,
        );
    }
    (Box::new(file), KeyStoreBackend::File)
}
