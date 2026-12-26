//! Small secrets kept outside the database: one Secret Service item (GNOME Keyring, KWallet) or, without a Secret
//! Service, one owner-only file in `secrets/`. Shared by the sync keyring (`keystore`) and the cloud sign-ins
//! (keyloom-cloud), as the Keychain is on macOS. Callers never log what they store.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use keyloom_storage::OwnerOnlyFile;

use crate::error::SyncError;

fn ks(e: impl std::fmt::Display) -> SyncError {
    SyncError::KeyStore(e.to_string())
}

/// One item in the default Secret Service collection, found by its `service` and `account` attributes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretServiceItem {
    pub service: String,
    pub account: String,
    pub label: String,
}

impl SecretServiceItem {
    pub fn new(
        service: impl Into<String>,
        account: impl Into<String>,
        label: impl Into<String>,
    ) -> Self {
        SecretServiceItem {
            service: service.into(),
            account: account.into(),
            label: label.into(),
        }
    }

    /// Whether a Secret Service answers on the session bus.
    pub fn is_available() -> bool {
        Self::connect().is_ok()
    }

    fn connect() -> Result<secret_service::blocking::SecretService<'static>, SyncError> {
        secret_service::blocking::SecretService::connect(secret_service::EncryptionType::Dh)
            .map_err(ks)
    }

    fn attributes(&self) -> HashMap<&str, &str> {
        HashMap::from([
            ("service", self.service.as_str()),
            ("account", self.account.as_str()),
        ])
    }

    pub fn load(&self) -> Result<Option<Vec<u8>>, SyncError> {
        let ss = Self::connect()?;
        let found = ss.search_items(self.attributes()).map_err(ks)?;
        let Some(item) = found.unlocked.first().or(found.locked.first()) else {
            return Ok(None);
        };
        item.ensure_unlocked().map_err(ks)?;
        item.get_secret().map(Some).map_err(ks)
    }

    /// Creates or replaces the item.
    pub fn save(&self, data: &[u8]) -> Result<(), SyncError> {
        let ss = Self::connect()?;
        let collection = ss.get_default_collection().map_err(ks)?;
        collection.ensure_unlocked().map_err(ks)?;
        collection
            .create_item(
                &self.label,
                self.attributes(),
                data,
                true,
                "application/json",
            )
            .map_err(ks)?;
        Ok(())
    }

    /// Deleting what isn't there is fine.
    pub fn delete(&self) -> Result<(), SyncError> {
        let ss = Self::connect()?;
        let found = ss.search_items(self.attributes()).map_err(ks)?;
        for item in found.unlocked.iter().chain(found.locked.iter()) {
            item.delete().map_err(ks)?;
        }
        Ok(())
    }
}

/// The fallback: a 0600 file in a 0700 directory, replaced atomically, never read through a symlink.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretFile {
    path: PathBuf,
    max_bytes: u64,
}

impl SecretFile {
    pub fn new(path: impl Into<PathBuf>, max_bytes: u64) -> Self {
        SecretFile {
            path: path.into(),
            max_bytes,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn exists(&self) -> bool {
        std::fs::symlink_metadata(&self.path).is_ok()
    }

    pub fn load(&self) -> Result<Option<Vec<u8>>, SyncError> {
        OwnerOnlyFile::read(&self.path, self.max_bytes).map_err(ks)
    }

    pub fn save(&self, data: &[u8]) -> Result<(), SyncError> {
        if let Some(dir) = self.path.parent() {
            keyloom_storage::create_private_dirs(dir).map_err(ks)?;
            OwnerOnlyFile::ensure_private_directory(dir).map_err(ks)?;
        }
        OwnerOnlyFile::write(data, &self.path).map_err(ks)
    }

    pub fn delete(&self) -> Result<(), SyncError> {
        match std::fs::remove_file(&self.path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(ks(e)),
            _ => Ok(()),
        }
    }
}
