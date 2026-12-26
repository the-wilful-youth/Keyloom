//! Scheduled backups (port of `AutoBackup.swift`), plus the cloud-folder shortcuts and the printable shortcut list that
//! live in the same Swift file.
//!
//! Threading: pure functions and blocking file work. The schedule (an hourly check while the app runs) lives in
//! `AppModel::begin_auto_backup_if_due`, which hands the backup itself to a worker thread as a data job.

use std::collections::BTreeMap;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Local, Utc};
use keyloom_core::Snippet;
use keyloom_core::filter::standard_compare;

use crate::data_services::ArchiveService;
use crate::user_message::AppError;

/// How often automatic backups run (Settings → Data & Backups).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum BackupFrequency {
    #[default]
    Off,
    Daily,
    Weekly,
}

impl BackupFrequency {
    pub const ALL: [BackupFrequency; 3] = [Self::Off, Self::Daily, Self::Weekly];

    pub fn raw_value(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Daily => "daily",
            Self::Weekly => "weekly",
        }
    }

    pub fn from_raw(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|f| f.raw_value() == raw)
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Daily => "Daily",
            Self::Weekly => "Weekly",
        }
    }

    pub fn interval(self) -> Option<chrono::Duration> {
        match self {
            Self::Off => None,
            Self::Daily => Some(chrono::Duration::hours(24)),
            Self::Weekly => Some(chrono::Duration::days(7)),
        }
    }
}

/// Backups into a user-chosen folder, keeping the newest `keep`. Same consistent copy as Back Up Now (sensitive
/// variables left out). Only files this type named are ever pruned; anything else in the folder is untouched.
pub struct AutoBackup;

impl AutoBackup {
    pub const PREFIX: &'static str = "Keyloom auto-backup ";
    pub const SUFFIX: &'static str = ".sqlite3";
    pub const KEEP_RANGE: RangeInclusive<usize> = 1..=100;

    /// "Keyloom auto-backup 2026-12-22 143012.sqlite3" (local time): sorts by name in time order.
    pub fn file_name(at: DateTime<Utc>) -> String {
        format!(
            "{}{}{}",
            Self::PREFIX,
            at.with_timezone(&Local).format("%Y-%m-%d %H%M%S"),
            Self::SUFFIX
        )
    }

    pub fn is_due(
        last: Option<DateTime<Utc>>,
        now: DateTime<Utc>,
        frequency: BackupFrequency,
    ) -> bool {
        let Some(interval) = frequency.interval() else {
            return false;
        };
        let Some(last) = last else {
            return true;
        };
        now - last >= interval || last > now // a clock set back shouldn't stall backups forever
    }

    /// Backs up into `folder`, then prunes. Returns the new file. Blocking.
    pub fn run(
        folder: &Path,
        keep: usize,
        now: DateTime<Utc>,
        store: &Path,
    ) -> Result<PathBuf, AppError> {
        let target = folder.join(Self::file_name(now));
        ArchiveService::backup(&target, false, store, false)?;
        let name = Self::file_name(now);
        Self::prune(folder, keep, Some(&name))?;
        Ok(target)
    }

    /// Deletes the oldest auto-backups beyond `keep` (at least one is always kept). Never follows or deletes
    /// symlinks. `sparing` (the file just written) counts first: after the clock is set back its name sorts oldest.
    pub fn prune(
        folder: &Path,
        keep: usize,
        sparing: Option<&str>,
    ) -> std::io::Result<Vec<PathBuf>> {
        let mut ours: Vec<PathBuf> = Vec::new();
        for entry in std::fs::read_dir(folder)? {
            let entry = entry?;
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if !name.starts_with(Self::PREFIX) || !name.ends_with(Self::SUFFIX) {
                continue;
            }
            // file_type() doesn't follow symlinks: a link with our name is neither regular nor ours.
            if entry.file_type().is_ok_and(|t| t.is_file()) {
                ours.push(entry.path());
            }
        }
        let name_of = |p: &PathBuf| p.file_name().map(|n| n.to_string_lossy().into_owned());
        ours.sort_by_key(|p| std::cmp::Reverse(name_of(p))); // newest first
        if let Some(i) = ours
            .iter()
            .position(|p| sparing.is_some() && name_of(p).as_deref() == sparing)
        {
            let spared = ours.remove(i);
            ours.insert(0, spared);
        }
        let excess: Vec<PathBuf> = ours.into_iter().skip(keep.max(1)).collect();
        for p in &excess {
            std::fs::remove_file(p)?;
        }
        Ok(excess)
    }
}

/// Folders of desktop sync clients on this machine, offered as one-click sync and backup locations. Keyloom never
/// signs in to any of them: the provider's own client moves the (encrypted) files. Linux has no common registry of
/// such folders (macOS has `~/Library/CloudStorage`), so these are the default folders of the Dropbox client, the
/// OneDrive client (abraunegg/onedrive) and the Nextcloud client, when they exist. Google Drive has no official Linux
/// client; signed-in Google Drive sync (keyloom-cloud) covers it.
pub struct CloudFolders;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Location {
    pub name: String,
    /// The folder's root; callers add their own subfolder.
    pub path: PathBuf,
}

impl CloudFolders {
    pub const SYNC_FOLDER_NAME: &'static str = "Keyloom Sync";

    pub fn available(home: &Path) -> Vec<Location> {
        [
            ("Dropbox", "Dropbox"),
            ("OneDrive", "OneDrive"),
            ("Nextcloud", "Nextcloud"),
        ]
        .into_iter()
        .map(|(name, dir)| (name, home.join(dir)))
        // metadata() follows symlinks: a symlinked sync folder counts too.
        .filter(|(_, p)| std::fs::metadata(p).is_ok_and(|m| m.is_dir()))
        .map(|(name, path)| Location {
            name: name.into(),
            path,
        })
        .collect()
    }
}

/// File → Print Shortcut List…: enabled snippets by folder (Unfiled last), each sorted by shortcut.
pub struct ShortcutSheet;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SheetGroup {
    pub folder: String,
    pub rows: Vec<SheetRow>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SheetRow {
    pub shortcut: String,
    pub name: String,
}

impl ShortcutSheet {
    pub fn groups(snippets: &[Snippet]) -> Vec<SheetGroup> {
        let mut by_folder: BTreeMap<String, Vec<&Snippet>> = BTreeMap::new();
        for s in snippets.iter().filter(|s| s.enabled) {
            by_folder
                .entry(s.folder.clone().unwrap_or_default())
                .or_default()
                .push(s);
        }
        let mut folders: Vec<String> = by_folder.keys().cloned().collect();
        folders.sort_by(|a, b| match (a.is_empty(), b.is_empty()) {
            (true, false) => std::cmp::Ordering::Greater,
            (false, true) => std::cmp::Ordering::Less,
            _ => standard_compare(a, b),
        });
        folders
            .into_iter()
            .map(|folder| {
                let mut rows = by_folder.remove(&folder).unwrap_or_default();
                rows.sort_by(|a, b| standard_compare(&a.shortcut, &b.shortcut));
                SheetGroup {
                    folder: if folder.is_empty() {
                        "Unfiled".into()
                    } else {
                        folder
                    },
                    rows: rows
                        .into_iter()
                        .map(|s| SheetRow {
                            shortcut: s.shortcut.clone(),
                            name: if s.name == s.shortcut {
                                String::new()
                            } else {
                                s.name.clone()
                            },
                        })
                        .collect(),
                }
            })
            .collect()
    }
}
