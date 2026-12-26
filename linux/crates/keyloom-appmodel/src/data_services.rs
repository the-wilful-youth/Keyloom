//! Import, export, backup and restore logic (port of `DataServices.swift`): `ArchiveService` (same adapters, limits and
//! all-or-nothing import as `keyloom import/export`), `ExclusionsModel` (apps in which the agent never expands) and
//! `LocalData` ("Delete All Local Data").
//!
//! Threading: `ArchiveService` and `LocalData` are plain blocking functions with no UI state; the app runs them as
//! data jobs off the main loop (`AppModel::begin_archive_operation`, `begin_restore`, `begin_delete_all`).
//! `ExclusionsModel` is main-loop state; each call is one short transaction.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use keyloom_core::{Paths, Snippet, SnippetArchive, ValidationError};
use keyloom_migration::{DelimitedText, ImportFormat, Importer};
use keyloom_storage::{
    BackupInfo, OpenMode, OwnerOnlyFile, Resolution, SnippetStore, StoreError, TestIsolation,
};
use keyloom_templates::TemplateCompiler;
use uuid::Uuid;

use crate::app::BUSY_MESSAGE;
use crate::library::{DataOperationLock, post_change};
use crate::user_message::{AppError, UserMessage};

/// A dry-run-validated import, ready to commit.
#[derive(Debug, Clone)]
pub struct Plan {
    pub format: ImportFormat,
    pub archive: SnippetArchive,
    pub warnings: Vec<String>,
    pub rejected_count: usize,
    /// Security review S-14: what imported templates can read or do, disclosed before importing.
    pub notes: Vec<String>,
}

impl Plan {
    pub fn snippets(&self) -> &[Snippet] {
        &self.archive.snippets
    }
    pub fn folders(&self) -> &[String] {
        self.archive.folders.as_deref().unwrap_or(&[])
    }
    pub fn variable_count(&self) -> usize {
        self.archive.variables.as_ref().map_or(0, |v| v.len())
    }
    pub fn counter_count(&self) -> usize {
        self.archive.counters.as_ref().map_or(0, |c| c.len())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExportScope {
    All,
    Folder(Uuid),
    Snippets(HashSet<Uuid>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExportFormat {
    Json,
    Csv,
}

pub struct ArchiveService;

impl ArchiveService {
    /// Reads, converts and fully validates a file against the database (dry run); nothing is written. `format` None
    /// detects it from the extension and content.
    pub fn prepare_import(
        file: &Path,
        format: Option<ImportFormat>,
        store: &Path,
    ) -> Result<Plan, AppError> {
        let size = std::fs::metadata(file).map(|m| m.len()).unwrap_or(0);
        if size > SnippetArchive::MAX_BYTES {
            return Err(ValidationError("the file is larger than 50 MB".into()).into());
        }
        let data = std::fs::read(file)?;
        let format = match format {
            Some(f) => f,
            None => ImportFormat::detect(&data, file.extension().and_then(|e| e.to_str()))?,
        };
        let converted = Importer::plan(&data, format)?;
        let mut archive = SnippetArchive::new(converted.snippets.clone());
        archive.folders = Some(converted.folders.clone());
        // Keyloom archives may also carry variables and counters (opt-in at commit).
        if format == ImportFormat::Keyloom {
            archive.variables =
                (!converted.variables.is_empty()).then(|| converted.variables.clone());
            archive.counters = (!converted.counters.is_empty()).then(|| converted.counters.clone());
        }
        let mut scratch = SnippetStore::open_mode(store, OpenMode::ScratchCopy)?;
        let checked = scratch.import_archive(&archive, true, true, true);
        scratch.close();
        checked?;
        Ok(Plan {
            format,
            notes: Self::notes(&converted.snippets),
            warnings: converted.warnings.iter().map(|w| w.to_string()).collect(),
            rejected_count: converted.rejected_count(),
            archive,
        })
    }

    pub fn notes(snippets: &[Snippet]) -> Vec<String> {
        let (mut clipboard, mut counters, mut nested, mut forms) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for s in snippets.iter().filter(|s| s.is_template) {
            let Ok(t) = TemplateCompiler::compile(&s.content) else {
                continue;
            };
            if t.uses_clipboard {
                clipboard.push(s.shortcut.as_str());
            }
            if t.uses_counters {
                counters.push(s.shortcut.as_str());
            }
            if !t.snippet_references.is_empty() {
                nested.push(s.shortcut.as_str());
            }
            if t.is_interactive() {
                forms.push(s.shortcut.as_str());
            }
        }
        let list = |l: &[&str]| -> String {
            let shown = l.iter().take(8).copied().collect::<Vec<_>>().join(", ");
            if l.len() > 8 {
                format!("{shown} (+{} more)", l.len() - 8)
            } else {
                shown
            }
        };
        let mut notes = Vec::new();
        if !clipboard.is_empty() {
            notes.push(format!("{} template(s) insert your clipboard when expanded: {}. Whatever you copied last (even a password) would be typed.", clipboard.len(), list(&clipboard)));
        }
        if !counters.is_empty() {
            notes.push(format!(
                "{} template(s) use counters: {}.",
                counters.len(),
                list(&counters)
            ));
        }
        if !nested.is_empty() {
            notes.push(format!(
                "{} template(s) insert other snippets: {}.",
                nested.len(),
                list(&nested)
            ));
        }
        if !forms.is_empty() {
            notes.push(format!(
                "{} template(s) open a form: {}.",
                forms.len(),
                list(&forms)
            ));
        }
        notes
    }

    pub fn commit_import(
        plan: &Plan,
        include_variables: bool,
        include_counters: bool,
        store: &Path,
        notify: bool,
    ) -> Result<(), AppError> {
        let mut s = SnippetStore::open(store)?;
        let result = s.import_archive(&plan.archive, include_variables, include_counters, false);
        s.close();
        result?;
        if notify {
            post_change();
        }
        Ok(())
    }

    /// Writes owner-only (0600, atomic). Variables only when named (so sensitive ones only when explicitly ticked);
    /// counters opt-in. CSV carries snippets only. Returns the number of snippets.
    pub fn export(
        file: &Path,
        scope: &ExportScope,
        format: ExportFormat,
        variable_names: &HashSet<String>,
        include_counters: bool,
        store: &Path,
    ) -> Result<usize, AppError> {
        let mut s = SnippetStore::open_mode(store, OpenMode::ReadOnly)?;
        let archive = (|| -> Result<SnippetArchive, StoreError> {
            let ids: Option<HashSet<Uuid>> = match scope {
                ExportScope::All => None,
                ExportScope::Folder(id) => Some(
                    s.all()?
                        .into_iter()
                        .filter(|x| x.folder_id == Some(*id))
                        .map(|x| x.id)
                        .collect(),
                ),
                ExportScope::Snippets(set) => Some(set.clone()),
            };
            s.export_archive(
                ids.as_ref(),
                ids.is_none(),
                variable_names,
                include_counters,
            )
        })();
        s.close();
        let archive = archive?;
        let data = match format {
            ExportFormat::Csv => DelimitedText::encode(&archive.snippets, ',').into_bytes(),
            ExportFormat::Json => archive.encode(),
        };
        OwnerOnlyFile::write(&data, file)?;
        Ok(archive.snippets.len())
    }

    // MARK: backup and restore

    /// A consistent copy of the database (0600). Sensitive variables are left out unless asked for.
    pub fn backup(
        file: &Path,
        include_sensitive_variables: bool,
        store: &Path,
        replacing_existing: bool,
    ) -> Result<(), AppError> {
        let mut s = SnippetStore::open_mode(store, OpenMode::ReadOnly)?;
        let result = s.backup(file, include_sensitive_variables, replacing_existing);
        s.close();
        Ok(result?)
    }

    /// Read-only check of a backup, for the confirmation.
    pub fn inspect_backup(file: &Path) -> Result<BackupInfo, AppError> {
        Ok(SnippetStore::validate_backup(file)?)
    }

    /// Replaces the database with the backup; the current one is kept next to it. Returns the kept file. (The app
    /// uses `AppModel::begin_restore`, which also stops the agent and coordinates locks.)
    pub fn restore(backup: &Path, store: &Path, notify: bool) -> Result<PathBuf, AppError> {
        let kept = SnippetStore::restore(backup, store)?;
        if notify {
            post_change();
        }
        Ok(kept)
    }
}

/// An app in which the agent never expands. `bundle_id` is the Linux app identity the agent sees: the Wayland
/// `app_id` or the X11 `WM_CLASS`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ExcludedAppEntry {
    pub bundle_id: String,
    pub name: String,
}

impl ExcludedAppEntry {
    pub fn new(bundle_id: impl Into<String>, name: impl Into<String>) -> Self {
        ExcludedAppEntry {
            bundle_id: bundle_id.into(),
            name: name.into(),
        }
    }
}

/// Apps in which the agent never expands (Settings → Expansion). Stored in the database, as on macOS.
#[derive(Debug)]
pub struct ExclusionsModel {
    apps: Vec<ExcludedAppEntry>,
    pub error: Option<String>,
    store_path: PathBuf,
    notifies: bool,
}

impl ExclusionsModel {
    pub fn new(store_path: impl Into<PathBuf>, notifies: bool) -> Self {
        ExclusionsModel {
            apps: Vec::new(),
            error: None,
            store_path: store_path.into(),
            notifies,
        }
    }

    pub fn standard() -> Self {
        Self::new(SnippetStore::default_path(), true)
    }

    pub fn apps(&self) -> &[ExcludedAppEntry] {
        &self.apps
    }

    /// The app a `.desktop` file describes: its `StartupWMClass` (what X11 and most Wayland compositors report), else
    /// the desktop file id (the Wayland `app_id` of GTK/Flatpak apps); `Name=` as the display name. None when the file
    /// can't be read or has no `[Desktop Entry]`.
    pub fn app_at(desktop_file: &Path) -> Option<ExcludedAppEntry> {
        let text = std::fs::read_to_string(desktop_file).ok()?;
        let mut in_entry = false;
        let (mut name, mut wm_class) = (None, None);
        for line in text.lines().map(str::trim) {
            if line.starts_with('[') {
                in_entry = line == "[Desktop Entry]";
                continue;
            }
            if !in_entry {
                continue;
            }
            if let Some(v) = line.strip_prefix("Name=") {
                name.get_or_insert_with(|| v.trim().to_owned());
            } else if let Some(v) = line.strip_prefix("StartupWMClass=") {
                wm_class.get_or_insert_with(|| v.trim().to_owned());
            }
        }
        let file_id = desktop_file
            .file_name()?
            .to_str()?
            .strip_suffix(".desktop")?
            .to_owned();
        let id = wm_class.filter(|c| !c.is_empty()).unwrap_or(file_id);
        if id.is_empty() || (name.is_none() && !text.contains("[Desktop Entry]")) {
            return None;
        }
        let name = name.filter(|n| !n.is_empty()).unwrap_or_else(|| id.clone());
        Some(ExcludedAppEntry::new(id, name))
    }

    pub fn load(&mut self) {
        self.perform(false, |_| Ok(()));
    }

    pub fn add(&mut self, app: &ExcludedAppEntry) {
        self.perform(true, |s| s.set_excluded(&app.bundle_id, &app.name, true));
    }

    pub fn remove(&mut self, app: &ExcludedAppEntry) {
        self.perform(true, |s| s.set_excluded(&app.bundle_id, &app.name, false));
    }

    /// The conservative defaults (password managers, keyring tools), seeded once per database (security review A-02).
    pub fn default_apps() -> Vec<ExcludedAppEntry> {
        SnippetStore::DEFAULT_EXCLUDED_APPS
            .iter()
            .map(|(id, name)| ExcludedAppEntry::new(*id, *name))
            .collect()
    }

    /// Re-adds any default the user removed; other exclusions and custom names are kept.
    pub fn restore_defaults(&mut self) {
        self.perform(true, |s| s.restore_default_exclusions());
    }

    fn perform(
        &mut self,
        notify: bool,
        body: impl FnOnce(&SnippetStore) -> Result<(), StoreError>,
    ) {
        if DataOperationLock::is_busy(&self.store_path) {
            self.error = Some(BUSY_MESSAGE.into());
            return;
        }
        let result = (|| -> Result<Vec<ExcludedAppEntry>, StoreError> {
            let mut store = SnippetStore::open(&self.store_path)?;
            let r = body(&store).and_then(|_| store.excluded_apps());
            store.close();
            Ok(r?
                .into_iter()
                .map(|a| ExcludedAppEntry::new(a.bundle_id, a.name))
                .collect())
        })();
        match result {
            Ok(apps) => {
                self.apps = apps;
                self.error = None;
                if notify && self.notifies {
                    post_change(); // the agent reloads its exclusion list
                }
            }
            Err(e) => self.error = Some(UserMessage::text(&e)),
        }
    }
}

/// "Delete All Local Data": removes Keyloom's data folder (database, backups kept by restore, markers, the secrets
/// fallback). The caller stops the agent first. `settings.json` (in the config folder) is left alone, as macOS
/// leaves its preferences.
pub struct LocalData;

/// The name the real data folder has (`$XDG_DATA_HOME/keyloom`); `erase` refuses any other.
pub const DATA_FOLDER_NAME: &str = "keyloom";
const REFUSED: &str = "/dev/null/keyloom-test-isolation-refused";

impl LocalData {
    pub fn support_directory() -> PathBuf {
        Self::support_directory_for(TestIsolation::resolve(), Paths::resolve().data)
    }

    /// Fail-closed under test isolation, like `SnippetStore::default_path()`: with a marker, only the test database's
    /// own folder (refused when it is named like the real one, so `erase` deletes nothing there); with an invalid
    /// marker, a path that can't exist. `data` is `Paths::data`; under `KEYLOOM_HOME` that is `$KEYLOOM_HOME/data`,
    /// which `erase` refuses (not named `keyloom`).
    pub fn support_directory_for(isolation: Resolution, data: PathBuf) -> PathBuf {
        match isolation {
            Ok(None) => data,
            Ok(Some(test)) => {
                let folder = test.parent().map(Path::to_path_buf).unwrap_or_default();
                let named_like_real = folder
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.eq_ignore_ascii_case(DATA_FOLDER_NAME));
                if named_like_real || folder.as_os_str().is_empty() {
                    PathBuf::from(REFUSED)
                } else {
                    folder
                }
            }
            Err(_) => PathBuf::from(REFUSED),
        }
    }

    /// Deletes `directory` and everything in it. Refuses anything but a real directory named `keyloom` owned by this
    /// user (never follows a symlink). A missing directory is not an error.
    pub fn erase(directory: &Path) -> Result<(), ValidationError> {
        let meta = match std::fs::symlink_metadata(directory) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => {
                return Err(ValidationError(format!(
                    "cannot inspect {}: errno {}",
                    directory.display(),
                    e.raw_os_error().unwrap_or(0)
                )));
            }
        };
        use std::os::unix::fs::MetadataExt;
        let uid = keyloom_ipc::agent::own_uid();
        if directory.file_name().and_then(|n| n.to_str()) != Some(DATA_FOLDER_NAME)
            || !meta.file_type().is_dir()
            || meta.uid() != uid
        {
            return Err(ValidationError(format!(
                "refusing to delete {}: not Keyloom's own data folder",
                directory.display()
            )));
        }
        // Rename first, atomically: the data (and the lock files maintenance holds) become unreachable at once, so no
        // process can lock a new lock file or create a database at the old path while the old one is being removed.
        let trash = directory.with_file_name(format!(
            ".{DATA_FOLDER_NAME}-deleting-{}",
            Uuid::new_v4().hyphenated().to_string().to_uppercase()
        ));
        std::fs::rename(directory, &trash).map_err(|e| {
            ValidationError(format!(
                "cannot delete {}: errno {}; nothing was deleted",
                directory.display(),
                e.raw_os_error().unwrap_or(0)
            ))
        })?;
        // remove_dir_all removes symlinks inside, never their targets.
        std::fs::remove_dir_all(&trash).map_err(|e| {
            ValidationError(format!(
                "Keyloom's data was moved to {} but not fully deleted: {e}. Delete that folder in your file manager.",
                trash.display()
            ))
        })
    }
}
