//! Sync configuration (port of `SyncSettings.swift`).

use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use keyloom_core::ValidationError;
use keyloom_core::model::iso8601;
use serde::{Deserialize, Serialize};

/// Stored next to the database as `sync.json` (0600). The app and `keyloom sync` share this file and so one setup.
/// The key lives in the key store. Fields are declared in sorted order, as macOS writes them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncSettings {
    /// The signed-in account's email, for display.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    pub enabled: bool,
    /// The shared folder; empty when `provider` is set.
    pub folder: String,
    #[serde(
        default,
        with = "iso8601::option",
        skip_serializing_if = "Option::is_none"
    )]
    pub last_attempt: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    #[serde(
        default,
        with = "iso8601::option",
        skip_serializing_if = "Option::is_none"
    )]
    pub last_success: Option<DateTime<Utc>>,
    /// None: folder sync. Otherwise the sign-in provider ("googleDrive", "oneDrive"; keyloom-cloud's provider kind),
    /// used only by the app: the CLI refuses to run a provider sync, so it stays free of network code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
}

impl SyncSettings {
    pub const MAX_BYTES: u64 = 65_536;

    pub fn new(folder: impl Into<String>, enabled: bool) -> Self {
        SyncSettings {
            account: None,
            enabled,
            folder: folder.into(),
            last_attempt: None,
            last_error: None,
            last_success: None,
            provider: None,
        }
    }

    /// Where the files go, as one comparable string: the folder path, or "<provider>:<account>".
    pub fn location(&self) -> String {
        match &self.provider {
            Some(p) => format!("{p}:{}", self.account.as_deref().unwrap_or("")),
            None => self.folder.clone(),
        }
    }

    pub fn path_for_store(store: &Path) -> PathBuf {
        store
            .parent()
            .unwrap_or_else(|| Path::new(""))
            .join("sync.json")
    }

    /// None when sync was never set up. Fails for an unreadable or oversized file.
    pub fn load(store: &Path) -> Result<Option<SyncSettings>, ValidationError> {
        let path = Self::path_for_store(store);
        if std::fs::symlink_metadata(&path).is_err() {
            return Ok(None);
        }
        keyloom_storage::OwnerOnlyFile::read(&path, Self::MAX_BYTES)
            .ok()
            .flatten()
            .and_then(|data| serde_json::from_slice(&data).ok())
            .map(Some)
            .ok_or_else(|| {
                ValidationError(format!(
                    "{} is unreadable; disable sync and set it up again",
                    path.display()
                ))
            })
    }

    pub fn save(&self, store: &Path) -> Result<(), ValidationError> {
        let path = Self::path_for_store(store);
        let data = serde_json::to_vec_pretty(self).map_err(|e| ValidationError(e.to_string()))?;
        keyloom_storage::OwnerOnlyFile::write(&data, &path)
            .map_err(|e| ValidationError(format!("cannot write {}: {e}", path.display())))
    }
}
