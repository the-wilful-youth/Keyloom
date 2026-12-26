//! `SnippetStore`: one SQLite connection (port of `SnippetStore.swift`). Not thread-safe: use from one thread, open
//! per task, close when done (the agent opens one per reload; the CLI one per command).

use crate::error::*;
use crate::isolation::TestIsolation;
use crate::lock::{DatabaseMaintenanceLock, LockMode};
use crate::migrations::MIGRATIONS;
use crate::owner_only::{OwnerOnlyFile, create_private_dirs};
use crate::paths::resolved;
use crate::rules;
use crate::{parse_uuid, uuid_string};
use chrono::{DateTime, Utc};
use keyloom_core::{Folder, Snippet, Trigger};
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags, Row, params};
use std::cell::Cell;
use std::collections::{BTreeMap, HashSet};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// How a store opens its file.
/// - `ReadWrite`: creates the file if needed and migrates it in place. Before upgrading an older schema it keeps a
///   copy of the original as `<name>.before-v<N>-<timestamp>` (N = the schema it is upgraded to; 0600; never deleted).
/// - `ReadOnly`: never creates, migrates, chmods or writes the file (SQLITE_OPEN_READONLY). Reads come from a
///   consistent in-memory snapshot, migrated in memory when the file has an older schema, so every read API works on
///   v1/v2 files; writes fail (`query_only`). A missing file is `NotFound("no database yet …")`; a newer schema is
///   refused.
/// - `ScratchCopy`: like `ReadOnly`, but the snapshot accepts writes, which are discarded on close (dry runs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenMode {
    ReadWrite,
    ReadOnly,
    ScratchCopy,
}

/// Options for `SnippetStore::open_with`. `busy_timeout_ms` bounds waits for another writer (the agent uses a short
/// one for counter reservations so an expansion never waits long). `coordinated` = false only for owners that
/// revalidate an idle connection under their own per-access lock; every other read-write connection holds the shared
/// maintenance lock until `close()`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StoreOptions {
    pub mode: OpenMode,
    pub check_integrity: bool,
    pub busy_timeout_ms: i64,
    pub coordinated: bool,
}

impl Default for StoreOptions {
    fn default() -> Self {
        StoreOptions {
            mode: OpenMode::ReadWrite,
            check_integrity: true,
            busy_timeout_ms: 5000,
            coordinated: true,
        }
    }
}

/// Live, enabled and tombstoned snippet counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SnippetCounts {
    pub live: i64,
    pub enabled: i64,
    pub tombstones: i64,
}

/// What the agent needs per enabled live snippet (the agent's `ShortcutIndex` entry).
pub use keyloom_core::index::Entry as IndexEntry;

/// Identity, size and change times of the database file: one `lstat`, no open. Every committed write changes mtime
/// (and repair replaces the inode), so equal stamps mean nothing to re-read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileStamp {
    device: u64,
    inode: u64,
    size: u64,
    mtime_ns: i64,
    ctime_ns: i64,
}

impl FileStamp {
    /// Same file (device and inode): false after restore or repair renamed a new file over the path, or a deletion.
    pub fn is_same_file(&self, other: Option<&FileStamp>) -> bool {
        other.is_some_and(|o| self.device == o.device && self.inode == o.inode)
    }
}

pub struct SnippetStore {
    pub(crate) path: PathBuf,
    pub(crate) mode: OpenMode,
    pub(crate) db: Option<Connection>,
    /// Read-only connection to the file when `db` is an in-memory snapshot; `backup` copies from it.
    pub(crate) file_db: Option<Connection>,
    pub(crate) device_id: String,
    pub(crate) file_schema_version: i64,
    pub(crate) kept_before_migration: Option<PathBuf>,
    /// The shared maintenance lock this read-write connection holds for its lifetime (dropped after the connection).
    maintenance: Option<DatabaseMaintenanceLock>,
    pub(crate) in_transaction: Cell<bool>,
}

impl Drop for SnippetStore {
    fn drop(&mut self) {
        self.close();
    }
}

// MARK: SQL helpers shared by every connection (trusted and untrusted).

pub(crate) fn text(r: &Row, i: usize) -> String {
    match r.get_ref(i) {
        Ok(ValueRef::Text(t)) | Ok(ValueRef::Blob(t)) => String::from_utf8_lossy(t).into_owned(),
        Ok(ValueRef::Integer(n)) => n.to_string(),
        Ok(ValueRef::Real(f)) => f.to_string(),
        _ => String::new(),
    }
}

pub(crate) fn opt_text(r: &Row, i: usize) -> Option<String> {
    match r.get_ref(i) {
        Ok(ValueRef::Null) | Err(_) => None,
        _ => Some(text(r, i)),
    }
}

pub(crate) fn int(r: &Row, i: usize) -> i64 {
    match r.get_ref(i) {
        Ok(ValueRef::Integer(n)) => n,
        Ok(ValueRef::Real(f)) => f as i64,
        Ok(ValueRef::Text(t)) => std::str::from_utf8(t)
            .ok()
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(0),
        _ => 0,
    }
}

pub(crate) fn is_null(r: &Row, i: usize) -> bool {
    matches!(r.get_ref(i), Ok(ValueRef::Null))
}

/// Prepared statements are cached per connection and reset after each use.
pub(crate) fn query<T, P: rusqlite::Params>(
    c: &Connection,
    sql: &str,
    p: P,
    mut f: impl FnMut(&Row) -> T,
) -> Result<Vec<T>> {
    let mut st = c.prepare_cached(sql).map_err(map_sqlite)?;
    let mut rows = st.query(p).map_err(map_sqlite)?;
    let mut out = Vec::new();
    while let Some(r) = rows.next().map_err(map_sqlite)? {
        out.push(f(r));
    }
    Ok(out)
}

pub(crate) fn exec(c: &Connection, sql: &str) -> Result<()> {
    c.execute_batch(sql).map_err(map_sqlite)
}

pub(crate) fn scalar_int<P: rusqlite::Params>(
    c: &Connection,
    sql: &str,
    p: P,
) -> Result<Option<i64>> {
    Ok(query(c, sql, p, |r| {
        if is_null(r, 0) { None } else { Some(int(r, 0)) }
    })?
    .into_iter()
    .next()
    .flatten())
}

pub(crate) fn scalar_text<P: rusqlite::Params>(
    c: &Connection,
    sql: &str,
    p: P,
) -> Result<Option<String>> {
    Ok(query(c, sql, p, |r| opt_text(r, 0))?
        .into_iter()
        .next()
        .flatten())
}

pub(crate) fn user_version(c: &Connection) -> Result<i64> {
    Ok(scalar_int(c, "PRAGMA user_version", [])?.unwrap_or(0))
}

pub(crate) fn quick_check(c: &Connection) -> Result<()> {
    let result = scalar_text(c, "PRAGMA quick_check", [])?;
    match result.as_deref() {
        Some("ok") => Ok(()),
        Some(m) => Err(StoreError::Corrupt(m.to_string())),
        None => Err(StoreError::Corrupt("quick_check returned nothing".into())),
    }
}

pub(crate) fn ms(d: &DateTime<Utc>) -> i64 {
    d.timestamp_millis()
}

pub(crate) fn date(ms: i64) -> DateTime<Utc> {
    DateTime::from_timestamp_millis(ms).unwrap_or_default()
}

/// The current time at the store's precision (milliseconds), so a returned value equals what a re-read gives.
pub(crate) fn now() -> DateTime<Utc> {
    date(Utc::now().timestamp_millis())
}

pub(crate) fn trigger(s: &str) -> Trigger {
    if s == "delimiter" {
        Trigger::Delimiter
    } else {
        Trigger::Immediate
    }
}

pub(crate) fn trigger_str(t: Trigger) -> &'static str {
    match t {
        Trigger::Immediate => "immediate",
        Trigger::Delimiter => "delimiter",
    }
}

/// Local time `20261226T190044`: `ISO8601DateFormatter` with date and time, no separators, no zone.
pub(crate) fn file_stamp_now() -> String {
    chrono::Local::now().format("%Y%m%dT%H%M%S").to_string()
}

impl SnippetStore {
    pub const SCHEMA_VERSION: i64 = MIGRATIONS.len() as i64;

    /// Snippet columns with the folder name joined in (live folders only). Use with `FROM {SOURCE}`.
    pub(crate) const COLUMNS: &'static str = "s.id, s.name, s.shortcut, s.content, s.description, f.name, s.trigger, \
        s.enabled, s.created_at, s.modified_at, s.revision, s.folder_id, s.is_template";
    pub(crate) const SOURCE: &'static str =
        "snippets s LEFT JOIN folders f ON f.id = s.folder_id AND f.deleted = 0";

    /// `KEYLOOM_DB` overrides the location (tests, benchmark datasets); otherwise `Paths::database()`. A
    /// test-isolation marker takes precedence and fails closed: an invalid marker yields a path that can't be opened,
    /// never the real database.
    pub fn default_path() -> PathBuf {
        match TestIsolation::resolve() {
            Ok(Some(test)) => return test,
            Err(_) => return PathBuf::from("/dev/null/keyloom-test-isolation-refused.sqlite3"),
            Ok(None) => {}
        }
        if let Some(p) = std::env::var_os("KEYLOOM_DB").filter(|p| !p.is_empty()) {
            return PathBuf::from(p);
        }
        keyloom_core::Paths::resolve().database()
    }

    /// Opens read-write (creating if needed), checks integrity and migrates.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::open_with(path, StoreOptions::default())
    }

    pub fn open_mode(path: impl AsRef<Path>, mode: OpenMode) -> Result<Self> {
        Self::open_with(
            path,
            StoreOptions {
                mode,
                ..StoreOptions::default()
            },
        )
    }

    pub fn open_with(path: impl AsRef<Path>, options: StoreOptions) -> Result<Self> {
        let path = path.as_ref();
        let mut store = SnippetStore {
            path: path.to_path_buf(),
            mode: options.mode,
            db: None,
            file_db: None,
            device_id: String::new(),
            file_schema_version: 0,
            kept_before_migration: None,
            maintenance: None,
            in_transaction: Cell::new(false),
        };
        if options.mode != OpenMode::ReadWrite {
            let real = resolved(path);
            let exists = real.as_ref().is_some_and(|r| r.exists());
            // A dry run against no database checks against an empty one; nothing is created on disk.
            if !exists && options.mode != OpenMode::ScratchCopy {
                return Err(StoreError::NotFound(format!(
                    "no database yet at {} (it is created by the first change)",
                    path.display()
                )));
            }
            if let (true, Some(real)) = (exists, real) {
                store.path = real;
            }
            store.open_snapshot(exists, options.check_integrity, options.busy_timeout_ms)?;
            return Ok(store);
        }
        let requested_dir = path.parent().unwrap_or(Path::new("."));
        create_private_dirs(requested_dir).map_err(|e| StoreError::Sqlite {
            code: SQLITE_CANTOPEN,
            message: format!(
                "cannot create {}: errno {}",
                requested_dir.display(),
                e.raw_os_error().unwrap_or(0)
            ),
        })?;
        let Some(url) = resolved(path) else {
            return Err(StoreError::Sqlite {
                code: SQLITE_CANTOPEN,
                message: format!("cannot resolve {}", requested_dir.display()),
            });
        };
        store.path = url.clone();
        if options.coordinated {
            // Before the file is created or opened: a replacement in progress elsewhere refuses the connection.
            match DatabaseMaintenanceLock::try_acquire_for_database(&url, LockMode::Shared)? {
                Some(lock) => store.maintenance = Some(lock),
                None => {
                    return Err(StoreError::Conflict(
                        DatabaseMaintenanceLock::BUSY_MESSAGE.into(),
                    ));
                }
            }
        }
        // Owner-only from the first byte: private directory, file created 0600 without following symlinks.
        OwnerOnlyFile::ensure_private_directory(url.parent().unwrap_or(Path::new("/")))
            .and_then(|_| OwnerOnlyFile::create_if_needed(&url))
            .map_err(|e| StoreError::Sqlite {
                code: SQLITE_CANTOPEN,
                message: e.0,
            })?;
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_NOFOLLOW
            | OpenFlags::SQLITE_OPEN_FULL_MUTEX;
        let conn = Connection::open_with_flags(&url, flags).map_err(raw_sqlite)?;
        conn.set_prepared_statement_cache_capacity(64);
        store.db = Some(conn);
        // SQLite creates its journal with the database file's permissions (0600, see above).
        store.exec(&format!(
            "PRAGMA busy_timeout = {}",
            options.busy_timeout_ms.max(0)
        ))?;
        // Overwrite deleted content on disk, so deleted snippets don't linger in free pages.
        store.exec("PRAGMA secure_delete = ON")?;
        // Rollback journal, not WAL, as on macOS (architecture ADR-4): one short-lived writer at a time, and restore
        // refuses a database with a pending journal or WAL.
        store.exec("PRAGMA journal_mode = DELETE")?;
        if options.check_integrity {
            quick_check(store.db()?)?;
        }
        store.file_schema_version = store.current_schema_version()?;
        if store.file_schema_version >= 1 && store.file_schema_version < Self::SCHEMA_VERSION {
            store.kept_before_migration = Some(store.keep_before_migration()?);
        }
        store.migrate()?;
        store.file_schema_version = store.current_schema_version()?;
        // A marker can only exist inside an apply transaction; one left by a bug must never silence the journal.
        if store.current_schema_version()? >= 3
            && store
                .scalar_int("SELECT 1 FROM meta WHERE key = 'sync_applying'", [])?
                .is_some()
        {
            store.exec("DELETE FROM meta WHERE key = 'sync_applying'")?;
        }
        store.device_id = store
            .scalar_text("SELECT value FROM meta WHERE key = 'device_id'", [])?
            .unwrap_or_default();
        store.seed_default_exclusions_if_needed()?;
        Ok(store)
    }

    /// ReadOnly/ScratchCopy: opens the file read-only, checks it, and snapshots it into memory (migrated there if older).
    fn open_snapshot(
        &mut self,
        from_file: bool,
        check_integrity: bool,
        busy_timeout_ms: i64,
    ) -> Result<()> {
        let mem_flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_FULL_MUTEX;
        if !from_file {
            let mem = Connection::open_in_memory_with_flags(mem_flags).map_err(|_| {
                StoreError::Sqlite {
                    code: SQLITE_CANTOPEN,
                    message: "cannot open an in-memory database".into(),
                }
            })?;
            self.db = Some(mem);
            self.migrate()?;
            self.device_id = self
                .scalar_text("SELECT value FROM meta WHERE key = 'device_id'", [])?
                .unwrap_or_default();
            return Ok(());
        }
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_NOFOLLOW
            | OpenFlags::SQLITE_OPEN_FULL_MUTEX;
        let file = Connection::open_with_flags(&self.path, flags).map_err(raw_sqlite)?;
        let _ = file.busy_timeout(std::time::Duration::from_millis(
            busy_timeout_ms.max(0) as u64
        ));
        if check_integrity {
            quick_check(&file)?;
        }
        self.file_schema_version = user_version(&file)?;
        if self.file_schema_version > Self::SCHEMA_VERSION {
            return Err(StoreError::NewerSchema {
                found: self.file_schema_version,
                supported: Self::SCHEMA_VERSION,
            });
        }
        let mut mem = Connection::open_in_memory_with_flags(mem_flags).map_err(raw_sqlite)?;
        copy_database(&file, &mut mem)?;
        mem.set_prepared_statement_cache_capacity(64);
        self.file_db = Some(file);
        self.db = Some(mem);
        self.migrate()?; // in memory only
        if self.mode == OpenMode::ReadOnly {
            self.exec("PRAGMA query_only = ON")?;
        }
        self.device_id = self
            .scalar_text("SELECT value FROM meta WHERE key = 'device_id'", [])?
            .unwrap_or_default();
        Ok(())
    }

    /// Keeps the pre-migration file as `<name>.before-v<N>-<timestamp>` (a 0600 consistent copy; never deleted).
    fn keep_before_migration(&self) -> Result<PathBuf> {
        let base = format!(
            "{}.before-v{}-{}",
            self.path.display(),
            Self::SCHEMA_VERSION,
            file_stamp_now()
        );
        let mut n = 1;
        loop {
            let kept = PathBuf::from(if n == 1 {
                base.clone()
            } else {
                format!("{base}-{n}")
            });
            if !kept.exists() {
                match self.write_backup(&kept, true, false) {
                    Ok(()) => return Ok(kept),
                    // Another process opening the same old database took this name between the check and the link.
                    Err(StoreError::Conflict(_)) if kept.exists() => {}
                    Err(e) => return Err(e),
                }
            }
            n += 1;
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn mode(&self) -> OpenMode {
        self.mode
    }

    pub fn device_id(&self) -> &str {
        &self.device_id
    }

    /// The schema of the file on disk (for ReadOnly/ScratchCopy it can be older than `current_schema_version()`).
    pub fn file_schema_version(&self) -> i64 {
        self.file_schema_version
    }

    /// The copy kept before this open migrated the file (ReadWrite only), if it did.
    pub fn kept_before_migration(&self) -> Option<&Path> {
        self.kept_before_migration.as_deref()
    }

    pub fn file_stamp(path: &Path) -> Option<FileStamp> {
        let path = resolved(path)?;
        let st = std::fs::symlink_metadata(path).ok()?;
        Some(FileStamp {
            device: st.dev(),
            inode: st.ino(),
            size: st.size(),
            mtime_ns: st.mtime() * 1_000_000_000 + st.mtime_nsec(),
            ctime_ns: st.ctime() * 1_000_000_000 + st.ctime_nsec(),
        })
    }

    /// Closes the connection(s), then releases the maintenance lock. Later calls fail with SQLITE_MISUSE.
    pub fn close(&mut self) {
        self.db = None;
        self.file_db = None;
        self.maintenance = None;
    }

    pub(crate) fn db(&self) -> Result<&Connection> {
        self.db.as_ref().ok_or_else(|| StoreError::Sqlite {
            code: SQLITE_MISUSE,
            message: "the store is closed".into(),
        })
    }

    pub(crate) fn exec(&self, sql: &str) -> Result<()> {
        exec(self.db()?, sql)
    }

    pub(crate) fn query<T, P: rusqlite::Params>(
        &self,
        sql: &str,
        p: P,
        f: impl FnMut(&Row) -> T,
    ) -> Result<Vec<T>> {
        query(self.db()?, sql, p, f)
    }

    pub(crate) fn run<P: rusqlite::Params>(&self, sql: &str, p: P) -> Result<()> {
        self.query(sql, p, |_| ()).map(|_| ())
    }

    pub(crate) fn changes(&self) -> Result<u64> {
        Ok(self.db()?.changes())
    }

    pub(crate) fn scalar_int<P: rusqlite::Params>(&self, sql: &str, p: P) -> Result<Option<i64>> {
        scalar_int(self.db()?, sql, p)
    }

    pub(crate) fn scalar_text<P: rusqlite::Params>(
        &self,
        sql: &str,
        p: P,
    ) -> Result<Option<String>> {
        scalar_text(self.db()?, sql, p)
    }

    // MARK: schema

    pub fn current_schema_version(&self) -> Result<i64> {
        user_version(self.db()?)
    }

    pub(crate) fn migrate(&self) -> Result<()> {
        let found = self.current_schema_version()?;
        if found > Self::SCHEMA_VERSION {
            return Err(StoreError::NewerSchema {
                found,
                supported: Self::SCHEMA_VERSION,
            });
        }
        if found == Self::SCHEMA_VERSION {
            return Ok(());
        }
        self.transaction(|| {
            // Re-read inside the write lock: another process may have migrated meanwhile.
            let v = self.current_schema_version()?;
            for sql in MIGRATIONS.iter().skip(v.max(0) as usize) {
                self.exec(sql)?;
            }
            self.exec(&format!("PRAGMA user_version = {}", Self::SCHEMA_VERSION))
        })
    }

    pub fn quick_check(&self) -> Result<()> {
        quick_check(self.db()?)
    }

    // MARK: reads

    pub(crate) fn snippet_from_row(r: &Row) -> Snippet {
        Snippet {
            id: parse_uuid(&text(r, 0)).unwrap_or_else(uuid::Uuid::new_v4),
            name: text(r, 1),
            shortcut: text(r, 2),
            content: text(r, 3),
            description: opt_text(r, 4),
            folder: opt_text(r, 5),
            folder_id: opt_text(r, 11).and_then(|s| parse_uuid(&s)),
            is_template: int(r, 12) != 0,
            trigger: trigger(&text(r, 6)),
            enabled: int(r, 7) != 0,
            created_at: date(int(r, 8)),
            modified_at: date(int(r, 9)),
            revision: int(r, 10),
        }
    }

    /// Live snippets ordered by shortcut, optionally only those in the folder with this name (case-insensitive).
    pub fn all(&self) -> Result<Vec<Snippet>> {
        let sql = format!(
            "SELECT {} FROM {} WHERE s.deleted = 0 ORDER BY s.shortcut",
            Self::COLUMNS,
            Self::SOURCE
        );
        self.query(&sql, [], Self::snippet_from_row)
    }

    pub fn all_in_folder(&self, folder: &str) -> Result<Vec<Snippet>> {
        let sql = format!(
            "SELECT {} FROM {} WHERE s.deleted = 0 AND f.name = ? COLLATE NOCASE ORDER BY s.shortcut",
            Self::COLUMNS,
            Self::SOURCE
        );
        self.query(&sql, [folder], Self::snippet_from_row)
    }

    /// By full UUID or by exact shortcut.
    pub fn find(&self, reference: &str) -> Result<Option<Snippet>> {
        if let Some(id) = parse_uuid(reference) {
            let sql = format!(
                "SELECT {} FROM {} WHERE s.deleted = 0 AND s.id = ?",
                Self::COLUMNS,
                Self::SOURCE
            );
            return Ok(self
                .query(&sql, [uuid_string(&id)], Self::snippet_from_row)?
                .into_iter()
                .next());
        }
        let sql = format!(
            "SELECT {} FROM {} WHERE s.deleted = 0 AND s.shortcut = ?",
            Self::COLUMNS,
            Self::SOURCE
        );
        Ok(self
            .query(&sql, [reference], Self::snippet_from_row)?
            .into_iter()
            .next())
    }

    /// Case-insensitive substring search over name, shortcut, content, description and folder.
    pub fn search(&self, text: &str) -> Result<Vec<Snippet>> {
        let escaped = text
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        let sql = format!(
            "SELECT {} FROM {} WHERE s.deleted = 0 AND (
              s.name LIKE ?1 ESCAPE '\\' OR s.shortcut LIKE ?1 ESCAPE '\\' OR s.content LIKE ?1 ESCAPE '\\'
              OR s.description LIKE ?1 ESCAPE '\\' OR f.name LIKE ?1 ESCAPE '\\')
            ORDER BY s.shortcut",
            Self::COLUMNS,
            Self::SOURCE
        );
        self.query(&sql, [format!("%{escaped}%")], Self::snippet_from_row)
    }

    /// What the agent needs: enabled live snippets, minimal columns.
    pub fn index_entries(&self) -> Result<Vec<IndexEntry>> {
        self.query("SELECT shortcut, content, trigger, is_template FROM snippets WHERE deleted = 0 AND enabled = 1", [], |r| {
            IndexEntry { shortcut: text(r, 0), expansion: text(r, 1), trigger: trigger(&text(r, 2)), is_template: int(r, 3) != 0 }
        })
    }

    /// Bodies of live snippets (enabled or not) by shortcut, for `{snippet:…}` references in templates:
    /// shortcut → (content, is_template).
    pub fn snippet_bodies(
        &self,
        shortcuts: &HashSet<String>,
    ) -> Result<BTreeMap<String, (String, bool)>> {
        let mut out = BTreeMap::new();
        for shortcut in shortcuts {
            let rows = self.query(
                "SELECT content, is_template FROM snippets WHERE deleted = 0 AND shortcut = ?",
                [shortcut],
                |r| (text(r, 0), int(r, 1) != 0),
            )?;
            if let Some(row) = rows.into_iter().next() {
                out.insert(shortcut.clone(), row);
            }
        }
        Ok(out)
    }

    pub fn counts(&self) -> Result<SnippetCounts> {
        let r = self.query(
            "SELECT COALESCE(SUM(deleted = 0), 0), COALESCE(SUM(deleted = 0 AND enabled = 1), 0), COALESCE(SUM(deleted = 1), 0) FROM snippets",
            [],
            |r| SnippetCounts { live: int(r, 0), enabled: int(r, 1), tombstones: int(r, 2) },
        )?;
        Ok(r.into_iter().next().unwrap_or_default())
    }

    // MARK: writes (each in its own IMMEDIATE transaction: the conflict check and the write see the same data)

    pub fn insert(&self, s: &Snippet) -> Result<()> {
        self.transaction(|| self.insert_locked(s))
    }

    /// Optimistic concurrency: fails with `Conflict` if the stored revision isn't `s.revision`.
    /// Returns the stored snippet (revision + 1, new modified_at).
    pub fn update(&self, s: &Snippet) -> Result<Snippet> {
        self.transaction(|| {
            self.validate(s)?;
            self.check_conflicts(s, Some(&s.id))?;
            let mut out = s.clone();
            out.revision = s.revision + 1;
            out.modified_at = now();
            let folder = self.resolve_folder(s)?;
            out.folder_id = folder.as_ref().map(|f| f.0);
            out.folder = folder.as_ref().map(|f| f.1.clone());
            self.run(
                "UPDATE snippets SET name = ?, shortcut = ?, content = ?, description = ?, folder_id = ?, is_template = ?, trigger = ?,
                  enabled = ?, modified_at = ?, revision = ?, device_id = ? WHERE id = ? AND revision = ? AND deleted = 0",
                params![
                    out.name,
                    out.shortcut,
                    out.content,
                    out.description,
                    out.folder_id.map(|id| uuid_string(&id)),
                    out.is_template as i64,
                    trigger_str(out.trigger),
                    out.enabled as i64,
                    ms(&out.modified_at),
                    out.revision,
                    self.device_id,
                    uuid_string(&s.id),
                    s.revision
                ],
            )?;
            if self.changes()? == 0 {
                let exists =
                    self.scalar_int("SELECT revision FROM snippets WHERE id = ? AND deleted = 0", [uuid_string(&s.id)])?;
                if let Some(current) = exists {
                    return Err(StoreError::Conflict(format!(
                        "snippet changed elsewhere (revision {current}, expected {})",
                        s.revision
                    )));
                }
                return Err(StoreError::NotFound(uuid_string(&s.id)));
            }
            Ok(out)
        })
    }

    /// Tombstone: keeps id/revision/timestamps for future sync, erases name, content and description.
    pub fn delete(&self, id: &uuid::Uuid) -> Result<()> {
        self.transaction(|| {
            self.run(
                "UPDATE snippets SET deleted = 1, name = '', content = '', description = NULL, folder = NULL, folder_id = NULL,
                  revision = revision + 1, modified_at = ?, device_id = ? WHERE id = ? AND deleted = 0",
                params![ms(&now()), self.device_id, uuid_string(id)],
            )?;
            if self.changes()? == 0 {
                return Err(StoreError::NotFound(uuid_string(id)));
            }
            Ok(())
        })
    }

    // MARK: folders

    pub fn folders(&self) -> Result<Vec<Folder>> {
        self.query(
            "SELECT id, name, created_at, modified_at, revision FROM folders WHERE deleted = 0 ORDER BY name COLLATE NOCASE",
            [],
            |r| Folder {
                id: parse_uuid(&text(r, 0)).unwrap_or_else(uuid::Uuid::new_v4),
                name: text(r, 1),
                created_at: date(int(r, 2)),
                modified_at: date(int(r, 3)),
                revision: int(r, 4),
            },
        )
    }

    /// Creates a folder; a live folder with the same name (case-insensitive) is a conflict.
    pub fn create_folder(&self, name: &str) -> Result<Folder> {
        self.transaction(|| self.create_folder_locked(name))
    }

    pub fn rename_folder(&self, id: &uuid::Uuid, name: &str) -> Result<()> {
        let trimmed = rules::trim(name);
        if let Some(p) = rules::folder_name_problem(trimmed) {
            return Err(StoreError::Invalid(p));
        }
        self.transaction(|| {
            let other = self.scalar_text(
                "SELECT id FROM folders WHERE deleted = 0 AND name = ? COLLATE NOCASE AND id != ?",
                params![trimmed, uuid_string(id)],
            )?;
            if other.is_some_and(|o| !o.is_empty()) {
                return Err(StoreError::Conflict(format!("a folder named “{trimmed}” already exists")));
            }
            self.run(
                "UPDATE folders SET name = ?, modified_at = ?, revision = revision + 1, device_id = ? WHERE id = ? AND deleted = 0",
                params![trimmed, ms(&now()), self.device_id, uuid_string(id)],
            )?;
            if self.changes()? == 0 {
                return Err(StoreError::NotFound(format!("folder {}", uuid_string(id))));
            }
            Ok(())
        })
    }

    /// Deletes the folder (tombstone). Its snippets are kept and become unfiled (each counts as an edit).
    pub fn delete_folder(&self, id: &uuid::Uuid) -> Result<()> {
        self.transaction(|| {
            self.run(
                "UPDATE snippets SET folder_id = NULL, revision = revision + 1, modified_at = ?, device_id = ?
                WHERE deleted = 0 AND folder_id = ?",
                params![ms(&now()), self.device_id, uuid_string(id)],
            )?;
            self.run(
                "UPDATE folders SET deleted = 1, modified_at = ?, revision = revision + 1, device_id = ? WHERE id = ? AND deleted = 0",
                params![ms(&now()), self.device_id, uuid_string(id)],
            )?;
            if self.changes()? == 0 {
                return Err(StoreError::NotFound(format!("folder {}", uuid_string(id))));
            }
            Ok(())
        })
    }

    /// Moves snippets into a folder (None: unfiled), in one transaction.
    pub fn move_snippets(&self, ids: &[uuid::Uuid], folder_id: Option<&uuid::Uuid>) -> Result<()> {
        self.transaction(|| {
            let folder = folder_id.map(uuid_string);
            if let Some(f) = &folder {
                if self.scalar_int("SELECT 1 FROM folders WHERE deleted = 0 AND id = ?", [f])?.is_none() {
                    return Err(StoreError::NotFound(format!("folder {f}")));
                }
            }
            for id in ids {
                self.run(
                    "UPDATE snippets SET folder_id = ?, revision = revision + 1, modified_at = ?, device_id = ?
                    WHERE deleted = 0 AND id = ? AND folder_id IS NOT ?",
                    params![folder, ms(&now()), self.device_id, uuid_string(id), folder],
                )?;
            }
            Ok(())
        })
    }

    pub(crate) fn create_folder_locked(&self, name: &str) -> Result<Folder> {
        let trimmed = rules::trim(name);
        if let Some(p) = rules::folder_name_problem(trimmed) {
            return Err(StoreError::Invalid(p));
        }
        if self
            .scalar_int(
                "SELECT 1 FROM folders WHERE deleted = 0 AND name = ? COLLATE NOCASE",
                [trimmed],
            )?
            .is_some()
        {
            return Err(StoreError::Conflict(format!(
                "a folder named “{trimmed}” already exists"
            )));
        }
        let mut folder = Folder::new(trimmed);
        folder.created_at = now();
        folder.modified_at = folder.created_at;
        self.run(
            "INSERT INTO folders (id, name, created_at, modified_at, revision, device_id) VALUES (?, ?, ?, ?, 1, ?)",
            params![uuid_string(&folder.id), trimmed, ms(&folder.created_at), ms(&folder.modified_at), self.device_id],
        )?;
        Ok(folder)
    }

    /// The folder a write should use: `folder_id` if set (must exist), else find-or-create by `folder` name, else none.
    pub(crate) fn resolve_folder(&self, s: &Snippet) -> Result<Option<(uuid::Uuid, String)>> {
        if let Some(id) = s.folder_id {
            let Some(name) = self.scalar_text(
                "SELECT name FROM folders WHERE deleted = 0 AND id = ?",
                [uuid_string(&id)],
            )?
            else {
                return Err(StoreError::Conflict(
                    "the snippet's folder no longer exists".into(),
                ));
            };
            return Ok(Some((id, name)));
        }
        let Some(name) = s
            .folder
            .as_deref()
            .map(rules::trim)
            .filter(|n| !n.is_empty())
        else {
            return Ok(None);
        };
        let row = self.query(
            "SELECT id, name FROM folders WHERE deleted = 0 AND name = ? COLLATE NOCASE",
            [name],
            |r| {
                (
                    parse_uuid(&text(r, 0)).unwrap_or_else(uuid::Uuid::new_v4),
                    text(r, 1),
                )
            },
        )?;
        if let Some(row) = row.into_iter().next() {
            return Ok(Some(row));
        }
        let created = self.create_folder_locked(name)?;
        Ok(Some((created.id, created.name)))
    }

    // MARK: template counters and variables

    /// Increments a counter and returns its new value (first use: 1). Must run inside `begin_transaction()`…`commit()`,
    /// so the reservation is undone if the expansion fails before committing.
    pub fn reserve_counter(&self, name: &str) -> Result<i64> {
        assert!(
            self.in_transaction.get(),
            "reserve_counter needs an open transaction"
        );
        if !rules::is_valid_template_name(name) {
            return Err(StoreError::Invalid(format!(
                "invalid counter name “{name}”"
            )));
        }
        let value = self.scalar_int(
            "INSERT INTO counters (name, value, modified_at) VALUES (?, 1, ?)
            ON CONFLICT(name) DO UPDATE SET value = value + 1, modified_at = excluded.modified_at
            RETURNING value",
            params![name, ms(&now())],
        )?;
        Ok(value.unwrap_or(1))
    }

    /// Current value (0 if never used), for previews: reading never changes a counter.
    pub fn counter_value(&self, name: &str) -> Result<i64> {
        Ok(self
            .scalar_int("SELECT value FROM counters WHERE name = ?", [name])?
            .unwrap_or(0))
    }

    /// (name, value) ordered by name.
    pub fn counters(&self) -> Result<Vec<(String, i64)>> {
        self.query("SELECT name, value FROM counters ORDER BY name", [], |r| {
            (text(r, 0), int(r, 1))
        })
    }

    /// Sets the value the next use continues from (the next expansion inserts value + 1). None = never used.
    pub fn set_counter(&self, name: &str, value: Option<i64>) -> Result<()> {
        if !rules::is_valid_template_name(name) {
            return Err(StoreError::Invalid(format!(
                "invalid counter name “{name}”"
            )));
        }
        self.transaction(|| match value {
            Some(v) => self.run(
                "INSERT INTO counters (name, value, modified_at) VALUES (?, ?, ?) ON CONFLICT(name) DO UPDATE SET value = excluded.value, modified_at = excluded.modified_at",
                params![name, v, ms(&now())],
            ),
            None => self.run("DELETE FROM counters WHERE name = ?", [name]),
        })
    }

    pub fn variables(&self) -> Result<BTreeMap<String, String>> {
        let rows = self.query(
            "SELECT name, value FROM variables WHERE deleted = 0",
            [],
            |r| (text(r, 0), text(r, 1)),
        )?;
        let mut out = BTreeMap::new();
        for (k, v) in rows {
            out.entry(k).or_insert(v);
        }
        Ok(out)
    }

    /// Sets (or with None, removes) a template variable. Every change bumps the revision; removing a synced variable
    /// leaves a tombstone (value erased) so the deletion syncs, removing a local-only one deletes the row.
    pub fn set_variable(&self, name: &str, value: Option<&str>) -> Result<()> {
        Self::check_variable(name, value)?;
        self.transaction(|| self.set_variable_locked(name, value))
    }

    pub(crate) fn check_variable(name: &str, value: Option<&str>) -> Result<()> {
        if !rules::is_valid_template_name(name) {
            return Err(StoreError::Invalid(format!(
                "invalid variable name “{name}”"
            )));
        }
        if let Some(p) = value.and_then(|v| {
            rules::length_problem(
                "variable value",
                v,
                rules::MAX_CONTENT_LENGTH,
                rules::MAX_CONTENT_UTF16,
            )
        }) {
            return Err(StoreError::Invalid(p));
        }
        Ok(())
    }

    pub(crate) fn set_variable_locked(&self, name: &str, value: Option<&str>) -> Result<()> {
        match value {
            Some(v) => self.run(
                "INSERT INTO variables (name, value, modified_at, device_id) VALUES (?, ?, ?, ?) ON CONFLICT(name) DO UPDATE SET
                  value = excluded.value, modified_at = excluded.modified_at, device_id = excluded.device_id, deleted = 0, revision = revision + 1",
                params![name, v, ms(&now()), self.device_id],
            ),
            None => {
                self.run("DELETE FROM variables WHERE name = ? AND synced = 0", [name])?;
                self.run(
                    "UPDATE variables SET value = '', deleted = 1, revision = revision + 1, modified_at = ?, device_id = ? WHERE name = ? AND deleted = 0",
                    params![ms(&now()), self.device_id, name],
                )
            }
        }
    }

    // MARK: explicit transactions (agent counter reservations)

    pub fn begin_transaction(&self) -> Result<()> {
        assert!(!self.in_transaction.get(), "nested transaction");
        self.exec("BEGIN IMMEDIATE")?;
        self.in_transaction.set(true);
        Ok(())
    }

    pub fn commit(&self) -> Result<()> {
        let r = self.exec("COMMIT");
        self.in_transaction.set(false);
        r
    }

    pub fn rollback(&self) {
        let _ = self.exec("ROLLBACK");
        self.in_transaction.set(false);
    }

    /// `BEGIN IMMEDIATE` … `COMMIT`, rolled back when `body` fails.
    pub(crate) fn transaction<T>(&self, body: impl FnOnce() -> Result<T>) -> Result<T> {
        self.transaction_then(true, body)
    }

    /// `commit` = false: the same transaction, rolled back after `body` succeeds (dry runs).
    pub(crate) fn transaction_then<T>(
        &self,
        commit: bool,
        body: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        assert!(!self.in_transaction.get(), "nested transaction");
        self.exec("BEGIN IMMEDIATE")?;
        self.in_transaction.set(true);
        let r = body().and_then(|v| {
            if commit {
                self.exec("COMMIT").map(|_| v)
            } else {
                self.exec("ROLLBACK").map(|_| v)
            }
        });
        if r.is_err() {
            let _ = self.exec("ROLLBACK");
        }
        self.in_transaction.set(false);
        r
    }

    // MARK: import

    /// All-or-nothing: every snippet is validated and conflict-checked (against the database and each other) before
    /// commit. `dry_run` runs the identical checks and inserts, then rolls back.
    pub fn import_snippets(
        &self,
        snippets: &[Snippet],
        folders: &[String],
        dry_run: bool,
    ) -> Result<()> {
        self.import_locked(
            snippets,
            folders,
            &BTreeMap::new(),
            &BTreeMap::new(),
            dry_run,
        )
    }

    /// Imports an archive in one transaction. Variables and counters are opt-in. Imported variables overwrite
    /// same-named ones; a counter only ever moves up (max of both), so an import never makes it repeat a number.
    pub fn import_archive(
        &self,
        archive: &keyloom_core::SnippetArchive,
        include_variables: bool,
        include_counters: bool,
        dry_run: bool,
    ) -> Result<()> {
        let empty_v = BTreeMap::new();
        let empty_c = BTreeMap::new();
        let variables = if include_variables {
            archive.variables.as_ref().unwrap_or(&empty_v)
        } else {
            &empty_v
        };
        let counters = if include_counters {
            archive.counters.as_ref().unwrap_or(&empty_c)
        } else {
            &empty_c
        };
        for (name, value) in variables {
            Self::check_variable(name, Some(value))?;
        }
        if let Some(name) = counters.keys().find(|n| !rules::is_valid_template_name(n)) {
            return Err(StoreError::Invalid(format!(
                "invalid counter name “{name}”"
            )));
        }
        let folders = archive.folders.clone().unwrap_or_default();
        self.import_locked(&archive.snippets, &folders, variables, counters, dry_run)
    }

    fn import_locked(
        &self,
        snippets: &[Snippet],
        folders: &[String],
        variables: &BTreeMap<String, String>,
        counters: &BTreeMap<String, i64>,
        dry_run: bool,
    ) -> Result<()> {
        // A dry run builds everything in the transaction, then rolls it back.
        self.transaction_then(!dry_run, || {
            for (name, value) in variables {
                self.set_variable_locked(name, Some(value))?;
            }
            for (name, value) in counters {
                self.run(
                    "INSERT INTO counters (name, value, modified_at) VALUES (?, ?, ?)
                    ON CONFLICT(name) DO UPDATE SET value = max(value, excluded.value), modified_at = excluded.modified_at",
                    params![name, value, ms(&now())],
                )?;
            }
            // Empty folders from the archive; existing names (case-insensitive) are reused, not duplicated.
            for name in folders {
                if self
                    .scalar_int("SELECT 1 FROM folders WHERE deleted = 0 AND name = ? COLLATE NOCASE", [rules::trim(name)])?
                    .is_none()
                {
                    self.create_folder_locked(name)?;
                }
            }
            for s in snippets {
                self.validate(s)?;
            }
            let ids: HashSet<uuid::Uuid> = snippets.iter().map(|s| s.id).collect();
            if ids.len() != snippets.len() {
                return Err(StoreError::Conflict("archive contains duplicate ids".into()));
            }
            let taken = self.query("SELECT id FROM snippets", [], |r| text(r, 0))?;
            if let Some(clash) = taken.iter().find(|t| parse_uuid(t).is_some_and(|u| ids.contains(&u))) {
                return Err(StoreError::Conflict(format!("id {clash} already exists in the database")));
            }
            let mut entries =
                self.query("SELECT shortcut, trigger FROM snippets WHERE deleted = 0", [], |r| (text(r, 0), trigger(&text(r, 1))))?;
            entries.extend(snippets.iter().map(|s| (s.shortcut.clone(), s.trigger)));
            let focus: HashSet<String> = snippets.iter().map(|s| s.shortcut.clone()).collect();
            let found = rules::conflicts(&entries, Some(&focus));
            if !found.is_empty() {
                let shown: Vec<String> = found.iter().take(10).map(|c| c.to_string()).collect();
                let more = if found.len() > 10 { format!(" (+{} more)", found.len() - 10) } else { String::new() };
                return Err(StoreError::Conflict(shown.join("; ") + &more));
            }
            for s in snippets {
                let mut s = s.clone();
                s.folder_id = None; // archives refer to folders by name
                self.insert_row(&s)?;
            }
            Ok(())
        })
    }

    // MARK: recovery

    /// Reads whatever live rows can still be read from a damaged database. Two passes, merged by id: a table scan in
    /// rowid order (stops at the first bad page) and point lookups by rowid (skips bad leaf pages). Nothing is
    /// recoverable this way if the table's root page is damaged; restore from `keyloom export` then.
    pub fn salvage(path: &Path) -> Vec<Snippet> {
        let Some(db) = open_damaged(path) else {
            return Vec::new();
        };
        // v2 keeps folder names in `folders`; recovered snippets carry the name (not the id) so `doctor --repair`
        // recreates folders in the new database. v1 databases have the name in `snippets.folder`.
        let mut folder_names = std::collections::HashMap::new();
        if let Ok(mut st) = db.prepare("SELECT id, name FROM folders WHERE deleted = 0") {
            if let Ok(mut rows) = st.query([]) {
                while let Ok(Some(r)) = rows.next() {
                    folder_names.insert(text(r, 0), text(r, 1));
                }
            }
        }
        let base = "id, name, shortcut, content, description, folder, trigger, enabled, created_at, modified_at, revision, deleted";
        let v2 = db
            .prepare("SELECT folder_id, is_template FROM snippets LIMIT 0")
            .is_ok();
        let columns = format!(
            "{base}{}",
            if v2 {
                ", folder_id, is_template"
            } else {
                ", NULL, 0"
            }
        );
        let mut found: BTreeMap<uuid::Uuid, Snippet> = BTreeMap::new();
        let mut collect = |r: &Row| {
            if int(r, 11) != 0 {
                return;
            }
            let folder = opt_text(r, 12)
                .and_then(|id| folder_names.get(&id).cloned())
                .or_else(|| opt_text(r, 5));
            let s = Snippet {
                id: parse_uuid(&text(r, 0)).unwrap_or_else(uuid::Uuid::new_v4),
                name: text(r, 1),
                shortcut: text(r, 2),
                content: text(r, 3),
                description: opt_text(r, 4),
                folder,
                folder_id: None,
                is_template: int(r, 13) != 0,
                trigger: trigger(&text(r, 6)),
                enabled: int(r, 7) != 0,
                created_at: date(int(r, 8)),
                modified_at: date(int(r, 9)),
                revision: int(r, 10),
            };
            if rules::validate(&s).is_ok() {
                found.insert(s.id, s);
            }
        };
        let mut max_rowid = 0i64;
        if let Ok(mut scan) = db.prepare(&format!(
            "SELECT {columns}, rowid FROM snippets NOT INDEXED"
        )) {
            if let Ok(mut rows) = scan.query([]) {
                while let Ok(Some(r)) = rows.next() {
                    collect(r);
                    max_rowid = max_rowid.max(int(r, 14));
                }
            }
        }
        if let Ok(mut probe) =
            db.prepare(&format!("SELECT {columns} FROM snippets WHERE rowid = ?"))
        {
            // Rowids are dense here (no explicit rowids, rare deletes): probe past the last hit, give up after 1,000
            // misses.
            let (mut rowid, mut misses) = (1i64, 0);
            while misses < 1_000 && rowid < 10_000_000 {
                let hit = match probe.query([rowid]) {
                    Ok(mut rows) => match rows.next() {
                        Ok(Some(r)) => {
                            collect(r);
                            true
                        }
                        _ => false,
                    },
                    Err(_) => false,
                };
                if hit {
                    misses = 0;
                } else if rowid > max_rowid {
                    misses += 1;
                }
                rowid += 1;
            }
        }
        let mut out: Vec<Snippet> = found.into_values().collect();
        out.sort_by(|a, b| a.shortcut.cmp(&b.shortcut));
        out
    }

    /// What `salvage` leaves out: live folder names (empty ones too), variables with their flags, counters. Best
    /// effort, table by table; a damaged table yields what was read before the damage. Without counters a repaired
    /// database would restart invoice-style numbers at 1, so `doctor --repair` must carry them over (`adopt_salvage`).
    pub fn salvage_extras(path: &Path) -> SalvageExtras {
        let Some(db) = open_damaged(path) else {
            return SalvageExtras::default();
        };
        fn rows(db: &Connection, sql: &str, mut body: impl FnMut(&Row)) -> bool {
            let Ok(mut st) = db.prepare(sql) else {
                return false;
            };
            if let Ok(mut rs) = st.query([]) {
                while let Ok(Some(r)) = rs.next() {
                    body(r);
                }
            }
            true
        }
        let mut folders = Vec::new();
        let mut variables = Vec::new();
        let mut counters = BTreeMap::new();
        rows(
            &db,
            "SELECT name FROM folders NOT INDEXED WHERE deleted = 0",
            |r| folders.push(text(r, 0)),
        );
        let v3 = rows(
            &db,
            "SELECT name, value, synced, sensitive FROM variables NOT INDEXED WHERE deleted = 0",
            |r| {
                variables.push(crate::VariableEntry {
                    name: text(r, 0),
                    value: text(r, 1),
                    synced: int(r, 2) != 0,
                    sensitive: int(r, 3) != 0,
                })
            },
        );
        if !v3 {
            rows(&db, "SELECT name, value FROM variables NOT INDEXED", |r| {
                variables.push(crate::VariableEntry::new(text(r, 0), text(r, 1)))
            });
        }
        rows(&db, "SELECT name, value FROM counters NOT INDEXED", |r| {
            counters.insert(text(r, 0), int(r, 1));
        });
        let folders: std::collections::BTreeSet<String> = folders
            .into_iter()
            .filter(|f| rules::folder_name_problem(f).is_none())
            .collect();
        SalvageExtras {
            folders: folders.into_iter().collect(),
            variables: variables
                .into_iter()
                .filter(|v| Self::check_variable(&v.name, Some(&v.value)).is_ok())
                .collect(),
            counters: counters
                .into_iter()
                .filter(|(k, _)| rules::is_valid_template_name(k))
                .collect(),
        }
    }

    /// Fills this (fresh) database with salvaged data: folders, snippets one by one (unreadable or clashing ones are
    /// skipped), variables with their flags, counters (only ever raised). Returns how many of each were restored.
    pub fn adopt_salvage(
        &self,
        snippets: &[Snippet],
        extras: &SalvageExtras,
    ) -> Result<AdoptReport> {
        let mut out = AdoptReport::default();
        for name in &extras.folders {
            if self.create_folder(name).is_ok() {
                out.folders += 1;
            }
        }
        for s in snippets {
            if self.insert(s).is_ok() {
                out.snippets += 1;
            }
        }
        for v in &extras.variables {
            self.set_variable_with_flags(&v.name, &v.value, Some(v.synced), Some(v.sensitive))?;
            out.variables += 1;
        }
        self.transaction(|| {
            for (name, value) in &extras.counters {
                self.run(
                    "INSERT INTO counters (name, value, modified_at) VALUES (?, ?, ?)
                    ON CONFLICT(name) DO UPDATE SET value = max(value, excluded.value), modified_at = excluded.modified_at",
                    params![name, value, ms(&now())],
                )?;
                out.counters += 1;
            }
            Ok(())
        })?;
        Ok(out)
    }

    // MARK: private helpers

    pub(crate) fn validate(&self, s: &Snippet) -> Result<()> {
        rules::validate(s).map_err(|e| StoreError::Invalid(format!("{}: {}", s.shortcut, e)))?;
        if s.is_template {
            if let Err(e) = keyloom_templates::TemplateCompiler::compile(&s.content) {
                return Err(StoreError::Invalid(format!(
                    "{}: template {}",
                    s.shortcut,
                    e.located(&s.content)
                )));
            }
        }
        Ok(())
    }

    pub(crate) fn check_conflicts(
        &self,
        s: &Snippet,
        excluding: Option<&uuid::Uuid>,
    ) -> Result<()> {
        let mut entries = self.query(
            "SELECT shortcut, trigger FROM snippets WHERE deleted = 0 AND id != ?",
            [excluding.map(uuid_string).unwrap_or_default()],
            |r| (text(r, 0), trigger(&text(r, 1))),
        )?;
        entries.push((s.shortcut.clone(), s.trigger));
        let focus = HashSet::from([s.shortcut.clone()]);
        match rules::conflicts(&entries, Some(&focus)).first() {
            Some(c) => Err(StoreError::Conflict(c.to_string())),
            None => Ok(()),
        }
    }

    fn insert_locked(&self, s: &Snippet) -> Result<()> {
        self.validate(s)?;
        self.check_conflicts(s, None)?;
        if self
            .scalar_int("SELECT 1 FROM snippets WHERE id = ?", [uuid_string(&s.id)])?
            .is_some()
        {
            return Err(StoreError::Conflict(format!(
                "id {} already exists",
                uuid_string(&s.id)
            )));
        }
        self.insert_row(s)
    }

    pub(crate) fn insert_row(&self, s: &Snippet) -> Result<()> {
        let folder = self.resolve_folder(s)?;
        self.run(
            "INSERT INTO snippets (id, name, shortcut, content, description, folder_id, is_template, trigger, enabled, created_at, modified_at,
              revision, device_id)
            VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            params![
                uuid_string(&s.id),
                s.name,
                s.shortcut,
                s.content,
                s.description,
                folder.map(|f| uuid_string(&f.0)),
                s.is_template as i64,
                trigger_str(s.trigger),
                s.enabled as i64,
                ms(&s.created_at),
                ms(&s.modified_at),
                s.revision,
                self.device_id
            ],
        )
    }
}

/// What `salvage_extras` reads besides snippets.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SalvageExtras {
    pub folders: Vec<String>,
    pub variables: Vec<crate::VariableEntry>,
    pub counters: BTreeMap<String, i64>,
}

/// Counts restored by `adopt_salvage`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AdoptReport {
    pub snippets: usize,
    pub folders: usize,
    pub variables: usize,
    pub counters: usize,
}

fn open_damaged(path: &Path) -> Option<Connection> {
    let path = resolved(path)?;
    Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
    .ok()
}

/// `sqlite3_backup` of a whole database in one step (consistent snapshot).
pub(crate) fn copy_database(from: &Connection, to: &mut Connection) -> Result<()> {
    use rusqlite::backup::{Backup, StepResult};
    let backup = Backup::new(from, to).map_err(raw_sqlite)?;
    match backup.step(-1).map_err(raw_sqlite)? {
        StepResult::Done => Ok(()),
        StepResult::Busy => Err(StoreError::Sqlite {
            code: SQLITE_BUSY,
            message: "database is locked".into(),
        }),
        StepResult::Locked => Err(StoreError::Sqlite {
            code: SQLITE_LOCKED,
            message: "database table is locked".into(),
        }),
        _ => Err(StoreError::Sqlite {
            code: SQLITE_ERROR,
            message: "backup did not complete".into(),
        }),
    }
}
