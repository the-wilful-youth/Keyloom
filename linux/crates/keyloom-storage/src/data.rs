//! Excluded apps, variable flags, selective export and backups (port of `SnippetStore+Data.swift`).

use crate::error::*;
use crate::owner_only::OwnerOnlyFile;
use crate::paths::{resolved, standardize};
use crate::rules;
use crate::store::{SnippetStore, copy_database, int, ms, now, text};
use crate::uuid_string;
use keyloom_core::{ArchiveMetadata, SnippetArchive};
use rusqlite::{Connection, OpenFlags, params};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use uuid::Uuid;

/// A template variable with its v3 flags. `synced`: shared through sync. `sensitive`: left out of archive exports
/// unless named explicitly, out of default backups, and never synced.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct VariableEntry {
    pub name: String,
    pub value: String,
    pub synced: bool,
    pub sensitive: bool,
}

impl VariableEntry {
    pub fn new(name: impl Into<String>, value: impl Into<String>) -> Self {
        VariableEntry {
            name: name.into(),
            value: value.into(),
            synced: false,
            sensitive: false,
        }
    }

    pub fn with_flags(
        name: impl Into<String>,
        value: impl Into<String>,
        synced: bool,
        sensitive: bool,
    ) -> Self {
        VariableEntry {
            name: name.into(),
            value: value.into(),
            synced,
            sensitive,
        }
    }
}

/// An app in which the agent never expands. On Linux `bundle_id` holds the app identity the agent's focus provider
/// reports: the Wayland `app_id` or the X11 `WM_CLASS`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ExcludedApp {
    pub bundle_id: String,
    pub name: String,
}

impl SnippetStore {
    /// Password managers and keyring tools excluded on first use (security review A-02), Linux identities in place of
    /// the macOS bundle ids: Flatpak/desktop app ids (also the Wayland `app_id`) and X11 `WM_CLASS` values of
    /// KeePassXC, 1Password, Bitwarden, GNOME Passwords and Keys (Seahorse) and GNOME Secrets.
    pub const DEFAULT_EXCLUDED_APPS: [(&'static str, &'static str); 7] = [
        ("org.keepassxc.KeePassXC", "KeePassXC"),
        ("keepassxc", "KeePassXC"),
        ("1Password", "1Password"),
        ("Bitwarden", "Bitwarden"),
        ("com.bitwarden.desktop", "Bitwarden"),
        ("org.gnome.seahorse.Application", "Passwords and Keys"),
        ("org.gnome.World.Secrets", "Secrets"),
    ];

    // MARK: excluded apps

    /// Apps in which the agent never expands, ordered by name.
    pub fn excluded_apps(&self) -> Result<Vec<ExcludedApp>> {
        self.query(
            "SELECT bundle_id, name FROM excluded_apps ORDER BY name COLLATE NOCASE, bundle_id",
            [],
            |r| ExcludedApp {
                bundle_id: text(r, 0),
                name: text(r, 1),
            },
        )
    }

    pub(crate) fn bundle_id_problem(id: &str) -> Option<String> {
        if id.is_empty()
            || rules::char_count(id) > 255
            || id.chars().any(|c| c.is_whitespace() || c.is_control())
        {
            return Some(format!(
                "invalid bundle identifier “{}”",
                rules::prefix(id, 80)
            ));
        }
        None
    }

    pub fn set_excluded(&self, bundle_id: &str, name: &str, excluded: bool) -> Result<()> {
        let id = rules::trim(bundle_id);
        if let Some(p) = Self::bundle_id_problem(id) {
            return Err(StoreError::Invalid(p));
        }
        self.transaction(|| {
            if excluded {
                let label = rules::prefix(rules::trim(name), rules::MAX_NAME_LENGTH);
                let label = if label.is_empty() { id.to_string() } else { label };
                self.run(
                    "INSERT INTO excluded_apps (bundle_id, name, added_at) VALUES (?, ?, ?) ON CONFLICT(bundle_id) DO UPDATE SET name = excluded.name",
                    params![id, label, ms(&now())],
                )
            } else {
                self.run("DELETE FROM excluded_apps WHERE bundle_id = ?", [id])
            }
        })
    }

    /// Adds the defaults once per database (new or migrated); later removals by the user are never undone by this.
    pub(crate) fn seed_default_exclusions_if_needed(&self) -> Result<()> {
        if self
            .scalar_int(
                "SELECT 1 FROM meta WHERE key = 'default_exclusions_seeded'",
                [],
            )?
            .is_some()
        {
            return Ok(());
        }
        self.transaction(|| {
            self.insert_default_exclusions()?;
            self.run("INSERT OR REPLACE INTO meta (key, value) VALUES ('default_exclusions_seeded', '1')", [])
        })
    }

    /// Settings → "Restore Default Exclusions": re-adds any default the user removed (existing names are kept).
    pub fn restore_default_exclusions(&self) -> Result<()> {
        self.transaction(|| self.insert_default_exclusions())
    }

    fn insert_default_exclusions(&self) -> Result<()> {
        for (id, name) in Self::DEFAULT_EXCLUDED_APPS {
            self.run(
                "INSERT OR IGNORE INTO excluded_apps (bundle_id, name, added_at) VALUES (?, ?, ?)",
                params![id, name, ms(&now())],
            )?;
        }
        Ok(())
    }

    // MARK: variable flags

    /// Sets a variable's value and flags in one transaction (security review A-06); None keeps the current flag
    /// (false for a new variable). One upsert, so the sync trigger only ever sees the final flags: a value marked
    /// sensitive is never journaled, not even transiently.
    pub fn set_variable_with_flags(
        &self,
        name: &str,
        value: &str,
        synced: Option<bool>,
        sensitive: Option<bool>,
    ) -> Result<()> {
        Self::check_variable(name, Some(value))?;
        self.transaction(|| {
            let current = self
                .query("SELECT synced, sensitive FROM variables WHERE name = ? AND deleted = 0", [name], |r| {
                    (int(r, 0) != 0, int(r, 1) != 0)
                })?
                .into_iter()
                .next();
            let synced = synced.or(current.map(|c| c.0)).unwrap_or(false);
            let sensitive = sensitive.or(current.map(|c| c.1)).unwrap_or(false);
            self.run(
                "INSERT INTO variables (name, value, modified_at, device_id, synced, sensitive) VALUES (?, ?, ?, ?, ?, ?)
                ON CONFLICT(name) DO UPDATE SET value = excluded.value, modified_at = excluded.modified_at, device_id = excluded.device_id,
                  deleted = 0, revision = revision + 1, synced = excluded.synced, sensitive = excluded.sensitive",
                params![name, value, ms(&now()), self.device_id, synced as i64, sensitive as i64],
            )
        })
    }

    /// Live variables with their flags, ordered by name. `variables()` stays the plain name → value map.
    pub fn variable_entries(&self) -> Result<Vec<VariableEntry>> {
        self.query(
            "SELECT name, value, synced, sensitive FROM variables WHERE deleted = 0 ORDER BY name",
            [],
            |r| VariableEntry {
                name: text(r, 0),
                value: text(r, 1),
                synced: int(r, 2) != 0,
                sensitive: int(r, 3) != 0,
            },
        )
    }

    /// A flag change counts as an edit (revision + 1), so it syncs. Turning `synced` on queues the variable for sync;
    /// turning it off stops sending it (peers keep their copy).
    pub fn set_variable_flags(&self, name: &str, synced: bool, sensitive: bool) -> Result<()> {
        self.transaction(|| {
            self.run(
                "UPDATE variables SET synced = ?, sensitive = ?, revision = revision + 1, modified_at = ?, device_id = ?
                WHERE name = ? AND deleted = 0 AND (synced != ? OR sensitive != ?)",
                params![synced as i64, sensitive as i64, ms(&now()), self.device_id, name, synced as i64, sensitive as i64],
            )?;
            if self.changes()? == 0
                && self.scalar_int("SELECT 1 FROM variables WHERE name = ? AND deleted = 0", [name])?.is_none()
            {
                return Err(StoreError::NotFound(format!("variable {name}")));
            }
            Ok(())
        })
    }

    // MARK: selective export

    /// Builds an archive. `snippet_ids` None = every live snippet. Folders: those used by the exported snippets, plus
    /// every snippet-less folder when `include_empty_folders`. Variables: exactly the live ones named in
    /// `variable_names` (sensitive ones are therefore only exported when explicitly named). Counters: all, when
    /// `include_counters`.
    pub fn export_archive(
        &self,
        snippet_ids: Option<&HashSet<Uuid>>,
        include_empty_folders: bool,
        variable_names: &HashSet<String>,
        include_counters: bool,
    ) -> Result<SnippetArchive> {
        let mut snippets = self.all()?;
        if let Some(ids) = snippet_ids {
            snippets.retain(|s| ids.contains(&s.id));
        }
        let mut folder_names: BTreeSet<String> =
            snippets.iter().filter_map(|s| s.folder.clone()).collect();
        if include_empty_folders {
            let used: HashSet<String> = self
                .query("SELECT DISTINCT folder_id FROM snippets WHERE deleted = 0 AND folder_id IS NOT NULL", [], |r| text(r, 0))?
                .into_iter()
                .collect();
            for f in self.folders()? {
                if !used.contains(&uuid_string(&f.id)) {
                    folder_names.insert(f.name);
                }
            }
        }
        let variables: BTreeMap<String, String> = self
            .variable_entries()?
            .into_iter()
            .filter(|v| variable_names.contains(&v.name))
            .map(|v| (v.name, v.value))
            .collect();
        let counters: Option<BTreeMap<String, i64>> = if include_counters {
            Some(self.counters()?.into_iter().collect())
        } else {
            None
        };
        let mut folders: Vec<String> = folder_names.into_iter().collect();
        // `localizedCaseInsensitiveCompare`, approximated by a case-insensitive comparison.
        folders.sort_by(|a, b| {
            a.to_lowercase()
                .cmp(&b.to_lowercase())
                .then_with(|| a.cmp(b))
        });
        let mut archive = SnippetArchive::new(snippets);
        archive.folders = Some(folders);
        archive.variables = if variables.is_empty() {
            None
        } else {
            Some(variables)
        };
        archive.counters = counters;
        archive.metadata = Some(ArchiveMetadata {
            exported_at: Some(keyloom_core::model::now()),
            generator: Some("Keyloom".into()),
            selective: Some(snippet_ids.is_some()),
        });
        Ok(archive)
    }

    // MARK: backup

    /// Consistent online copy (sqlite3_backup) to `path`, created owner-only (0600) and moved into place atomically.
    /// Fails if `path` exists unless replacement was confirmed. Sensitive variables are removed from the copy unless
    /// `include_sensitive_variables` (security review S-18). Copies the file as it is on disk: a read-only store of
    /// an older schema produces a copy of that schema, and the source file is never written. Refuses a target in the
    /// source database's folder or the real data folder (`backup_target_problem`).
    pub fn backup(
        &self,
        path: &Path,
        include_sensitive_variables: bool,
        replacing_existing: bool,
    ) -> Result<()> {
        let Some(target) = resolved(path) else {
            return Err(StoreError::Invalid(format!(
                "cannot resolve {}",
                path.parent().unwrap_or(Path::new("")).display()
            )));
        };
        let support = crate::isolation::TestIsolation::support_directory();
        if let Some(problem) = Self::backup_target_problem(&target, &self.path, &support) {
            return Err(StoreError::Invalid(problem));
        }
        self.write_backup(&target, include_sensitive_variables, replacing_existing)
    }

    /// Defect D-3: a saved backup must never land next to a database or in the real data folder, where it could
    /// replace the live (or, while isolated, the real) database without a before-restore copy, or a held lock file.
    /// Folders compared resolved and case-insensitively, as TestIsolation does.
    pub(crate) fn backup_target_problem(
        target: &Path,
        source: &Path,
        support: &Path,
    ) -> Option<String> {
        fn canonical(dir: &Path) -> String {
            std::fs::canonicalize(dir)
                .unwrap_or_else(|_| standardize(dir))
                .to_string_lossy()
                .to_lowercase()
        }
        let parent = |p: &Path| {
            p.parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| PathBuf::from("/"))
        };
        let folder = canonical(&parent(target));
        if folder == canonical(&parent(source)) {
            return Some("a backup cannot be saved in the database's own folder".into());
        }
        if folder == canonical(support) {
            return Some("a backup cannot be saved in Keyloom's data folder".into());
        }
        None
    }

    /// The copy itself, without the folder rule: also keeps the pre-migration copy next to the database.
    pub(crate) fn write_backup(
        &self,
        path: &Path,
        include_sensitive_variables: bool,
        replacing_existing: bool,
    ) -> Result<()> {
        let Some(target) = resolved(path) else {
            return Err(StoreError::Invalid(format!(
                "cannot resolve {}",
                path.parent().unwrap_or(Path::new("")).display()
            )));
        };
        let same_source = StoreError::Invalid("a backup cannot replace its source database".into());
        if target == self.path {
            return Err(same_source);
        }
        if let Some(source) = Self::file_stamp(&self.path) {
            if Self::file_stamp(&target).is_some_and(|t| t.is_same_file(Some(&source))) {
                return Err(same_source);
            }
        }
        if !replacing_existing && target.exists() {
            return Err(StoreError::Conflict(format!(
                "{} already exists",
                target.display()
            )));
        }
        let strip = !include_sensitive_variables && self.file_schema_version >= 3; // older schemas have no flag
        // A stripped copy is built in the database's private folder, so the target folder (maybe cloud-synced) never
        // holds the unstripped copy or its journal.
        let cant_open = |e: crate::owner_only::Failure| StoreError::Sqlite {
            code: SQLITE_CANTOPEN,
            message: e.0,
        };
        let temp = OwnerOnlyFile::create_temp(if strip { &self.path } else { &target })
            .map_err(cant_open)?;
        let mut staged: Option<PathBuf> = None; // the stripped copy next to the target, when on another file system
        let result = (|| -> Result<()> {
            let mut dest = Connection::open_with_flags(
                &temp,
                OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
            )
            .map_err(raw_sqlite)?;
            let source = self.file_db.as_ref().map_or_else(|| self.db(), Ok)?;
            copy_database(source, &mut dest)?;
            // Self-contained file: no journal next to it.
            let _ = dest.execute_batch("PRAGMA journal_mode = DELETE");
            if strip {
                // SA3-2: conflict copies carry the value and synced hashes digest it, whenever the variable became
                // sensitive; removed explicitly rather than relying on the erase trigger (which keeps remote_hash).
                let names = "SELECT name FROM variables WHERE sensitive = 1";
                dest.execute_batch(&format!(
                    "PRAGMA secure_delete = ON;
                    DELETE FROM sync_conflicts WHERE kind = 'variable' AND record_id IN ({names});
                    DELETE FROM sync_state WHERE kind = 'variable' AND record_id IN ({names});
                    DELETE FROM variables WHERE sensitive = 1"
                ))
                .map_err(raw_sqlite)?;
            }
            drop(dest);
            let install = |file: &Path| {
                if replacing_existing {
                    std::fs::rename(file, &target)
                } else {
                    std::fs::hard_link(file, &target)
                }
            };
            let mut installed = install(&temp);
            if installed.as_ref().err().and_then(|e| e.raw_os_error())
                == Some(rustix::io::Errno::XDEV.raw_os_error())
            {
                let copy = OwnerOnlyFile::create_temp(&target).map_err(cant_open)?;
                staged = Some(copy.clone());
                let bytes = std::fs::read(&temp).map_err(|e| StoreError::Sqlite {
                    code: SQLITE_CANTOPEN,
                    message: format!("cannot read {}: {e}", temp.display()),
                })?;
                OwnerOnlyFile::write(&bytes, &copy).map_err(cant_open)?;
                installed = install(&copy);
            }
            if let Err(e) = installed {
                return Err(StoreError::Conflict(format!(
                    "cannot save {}: errno {}",
                    target.display(),
                    e.raw_os_error().unwrap_or(0)
                )));
            }
            Ok(())
        })();
        let _ = std::fs::remove_file(&temp);
        if let Some(staged) = &staged {
            let _ = std::fs::remove_file(staged);
        }
        result
    }
}
