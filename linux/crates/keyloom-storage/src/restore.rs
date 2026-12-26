//! Restore treats a backup as untrusted input (security review A-01; port of `SnippetStore+Restore.swift`): the file
//! is opened read-only on a restricted connection, its schema must match the one Keyloom's own migrations produce for
//! its version (no extra triggers, views, indexes or columns), and its rows are copied value by value into a new
//! database built by those migrations, then validated like an import. Only a fully built and validated copy is
//! swapped in.

use crate::error::*;
use crate::migrations::MIGRATIONS;
use crate::owner_only::OwnerOnlyFile;
use crate::paths::resolved;
use crate::rules;
use crate::store::{SnippetStore, file_stamp_now, int, text};
use crate::{parse_uuid, uuid_string};
use keyloom_core::SnippetArchive;
use rusqlite::config::DbConfig;
use rusqlite::limits::Limit;
use rusqlite::types::ToSqlOutput;
use rusqlite::{Connection, OpenFlags, Row};
use rustix::fs::{Mode, OFlags};
use std::io::Read;
use std::path::{Path, PathBuf};

/// Test hook run on the built copy right before the swap.
pub(crate) type BeforeSwap<'a> = &'a dyn Fn(&Path) -> Result<()>;

/// Live counts and schema of a backup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BackupInfo {
    pub snippets: i64,
    pub folders: i64,
    pub schema: i64,
}

impl SnippetStore {
    /// Largest backup file accepted (4 × the archive import limit: a database carries indexes, journal and tombstones).
    pub const MAX_BACKUP_BYTES: u64 = SnippetArchive::MAX_BYTES * 4;
    /// Rows per table (snippets including tombstones, sync journal, …) accepted from a backup.
    pub(crate) const MAX_BACKUP_ROWS: i64 = 1_000_000;
    /// Largest single value read from a backup (SQLITE_LIMIT_LENGTH); a valid snippet body is at most ~320 KB.
    pub(crate) const MAX_BACKUP_VALUE_BYTES: i32 = 1 << 20;

    /// Checks a backup without changing it: regular file, size, SQLite header, restricted read-only open, schema
    /// version and exact structure, `integrity_check`, row limits.
    pub fn validate_backup(path: &Path) -> Result<BackupInfo> {
        let db = Self::open_untrusted(path)?;
        Self::inspect_untrusted(&db)
    }

    /// Builds a new database from `backup`'s records, keeps the live database as `<name>.before-restore-<timestamp>`
    /// (a hard link: never deleted, never copied over) and atomically renames the new one over `live`. Returns the
    /// kept file. Any failure before the rename leaves `live` untouched and removes the partial copy. The live path
    /// never disappears, so a concurrent opener sees either the old or the restored database. Close other writers
    /// first; a pending rollback journal makes this refuse rather than risk applying it to the new file.
    pub fn restore(backup: &Path, live: &Path) -> Result<PathBuf> {
        Self::restore_with(backup, live, None)
    }

    /// `before_swap` (tests): runs after the copy is built and validated, right before the swap.
    pub(crate) fn restore_with(
        backup: &Path,
        live: &Path,
        before_swap: Option<BeforeSwap<'_>>,
    ) -> Result<PathBuf> {
        let target = match resolved(live) {
            Some(t) if t.exists() => t,
            _ => return Err(StoreError::NotFound(live.display().to_string())),
        };
        let sidecar = |suffix: &str| PathBuf::from(format!("{}{suffix}", target.display()));
        if sidecar("-journal").exists() || sidecar("-wal").exists() {
            return Err(StoreError::Conflict(
                "the live database has a pending journal; close Keyloom and its agent, then try again".into(),
            ));
        }
        let source = Self::open_untrusted(backup)?;
        let info = Self::inspect_untrusted(&source)?;
        let temp = OwnerOnlyFile::create_temp(&target).map_err(|e| StoreError::Sqlite {
            code: SQLITE_CANTOPEN,
            message: e.0,
        })?;
        let discard = || {
            let _ = std::fs::remove_file(&temp);
            let _ = std::fs::remove_file(format!("{}-journal", temp.display()));
        };
        let built = (|| -> Result<()> {
            Self::build_trusted_copy(&source, info.schema, &temp)?;
            let mut store = SnippetStore::open(&temp)?;
            store.validate_restored_records()?;
            store.close();
            if let Some(hook) = before_swap {
                hook(&temp)?;
            }
            Ok(())
        })();
        if let Err(e) = built {
            discard();
            return Err(e);
        }
        let stamp = file_stamp_now();
        let mut kept = sidecar(&format!(".before-restore-{stamp}"));
        let mut n = 1;
        loop {
            match std::fs::hard_link(&target, &kept) {
                Ok(()) => break,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && n < 100 => {
                    n += 1;
                    kept = sidecar(&format!(".before-restore-{stamp}-{n}"));
                }
                Err(e) => {
                    discard();
                    return Err(StoreError::Sqlite {
                        code: SQLITE_CANTOPEN,
                        message: format!(
                            "cannot keep the current database: errno {}",
                            e.raw_os_error().unwrap_or(0)
                        ),
                    });
                }
            }
        }
        if let Err(e) = std::fs::rename(&temp, &target) {
            discard();
            let _ = std::fs::remove_file(&kept); // only a second name of the unchanged live file
            return Err(StoreError::Sqlite {
                code: SQLITE_CANTOPEN,
                message: format!(
                    "cannot install the backup: errno {} (the current database is unchanged)",
                    e.raw_os_error().unwrap_or(0)
                ),
            });
        }
        Ok(kept)
    }

    // MARK: untrusted source

    /// Regular file (no symlink, no FIFO), size limit, SQLite header, then a read-only connection that runs no code
    /// from the file's schema and loads no extensions.
    pub(crate) fn open_untrusted(path: &Path) -> Result<Connection> {
        let Some(real) = resolved(path) else {
            return Err(StoreError::NotFound(path.display().to_string()));
        };
        let fd = match rustix::fs::open(
            &real,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        ) {
            Ok(fd) => fd,
            Err(e) if e == rustix::io::Errno::NOENT => {
                return Err(StoreError::NotFound(path.display().to_string()));
            }
            Err(e) => {
                return Err(StoreError::Invalid(format!(
                    "cannot open the backup: errno {}",
                    e.raw_os_error()
                )));
            }
        };
        let st = rustix::fs::fstat(&fd)
            .map_err(|_| StoreError::Invalid("not a Keyloom backup (not a regular file)".into()))?;
        if rustix::fs::FileType::from_raw_mode(st.st_mode as _) != rustix::fs::FileType::RegularFile
        {
            return Err(StoreError::Invalid(
                "not a Keyloom backup (not a regular file)".into(),
            ));
        }
        if st.st_size as u64 > Self::MAX_BACKUP_BYTES {
            return Err(StoreError::Invalid(format!(
                "the backup is larger than {} MB",
                Self::MAX_BACKUP_BYTES / 1_000_000
            )));
        }
        let mut header = [0u8; 16];
        let mut file = std::fs::File::from(fd);
        if file.read_exact(&mut header).is_err() || &header != b"SQLite format 3\0" {
            return Err(StoreError::Invalid(
                "not a Keyloom database (not a SQLite file)".into(),
            ));
        }
        drop(file);
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_NOFOLLOW
            | OpenFlags::SQLITE_OPEN_FULL_MUTEX;
        let db = Connection::open_with_flags(&real, flags)
            .map_err(|e| StoreError::Corrupt(sqlite_parts(&e).1))?;
        Self::restrict(&db)?;
        Ok(db)
    }

    pub(crate) fn restrict(db: &Connection) -> Result<()> {
        let _ = db.set_limit(Limit::SQLITE_LIMIT_LENGTH, Self::MAX_BACKUP_VALUE_BYTES);
        // Extension loading is compiled out of the bundled SQLite (rusqlite's `load_extension` feature is off), so
        // there is nothing to turn off; `load_extension()` is unavailable to SQL too.
        if Self::defensive(db, 1) != Some(true) {
            return Err(StoreError::Sqlite {
                code: SQLITE_ERROR,
                message: "cannot restrict the backup's SQLite connection".into(),
            });
        }
        db.execute_batch(
            "PRAGMA trusted_schema = OFF; PRAGMA query_only = ON; PRAGMA cell_size_check = ON",
        )
        .map_err(raw_sqlite)
    }

    /// SQLITE_DBCONFIG_DEFENSIVE: 1 turns it on, 0 off, -1 only reads. Returns the value read back (None: the call
    /// failed), so callers fail closed.
    pub(crate) fn defensive(db: &Connection, value: i32) -> Option<bool> {
        if value < 0 {
            return db.db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE).ok();
        }
        db.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, value != 0)
            .ok()
    }

    /// Schema version, exact structure, integrity and row limits of an untrusted backup; returns its live counts.
    pub(crate) fn inspect_untrusted(db: &Connection) -> Result<BackupInfo> {
        let schema = Self::untrusted_int(db, "PRAGMA user_version")?;
        if schema < 1 {
            return Err(StoreError::Invalid(
                "not a Keyloom database (schema 0)".into(),
            ));
        }
        if schema > Self::SCHEMA_VERSION {
            return Err(StoreError::NewerSchema {
                found: schema,
                supported: Self::SCHEMA_VERSION,
            });
        }
        // Before anything reads table data: a view, trigger or altered table never gets the chance to run or mislead.
        if Self::schema_objects(db)? != Self::reference_schema(schema)? {
            return Err(StoreError::Invalid(format!(
                "not a Keyloom backup: its tables, indexes, triggers or views differ from Keyloom's schema v{schema}"
            )));
        }
        let mut problems = Vec::new();
        Self::untrusted_rows(db, "PRAGMA integrity_check(20)", |r| {
            problems.push(text(r, 0));
            Ok(())
        })?;
        if problems != ["ok"] {
            return Err(StoreError::Corrupt(
                problems
                    .iter()
                    .take(5)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("; "),
            ));
        }
        for table in Self::tables(db)? {
            if Self::untrusted_int(db, &format!("SELECT count(*) FROM \"{table}\""))?
                > Self::MAX_BACKUP_ROWS
            {
                return Err(StoreError::Invalid(format!(
                    "the backup's {table} table has more than {} rows",
                    Self::MAX_BACKUP_ROWS
                )));
            }
        }
        let snippets = Self::untrusted_int(db, "SELECT count(*) FROM snippets WHERE deleted = 0")?;
        if snippets > SnippetArchive::MAX_SNIPPETS as i64 {
            return Err(StoreError::Invalid(format!(
                "the backup has more than {} snippets",
                SnippetArchive::MAX_SNIPPETS
            )));
        }
        let folders = if schema >= 2 {
            Self::untrusted_int(db, "SELECT count(*) FROM folders WHERE deleted = 0")?
        } else {
            Self::untrusted_int(
                db,
                "SELECT count(DISTINCT lower(trim(folder))) FROM snippets WHERE deleted = 0 AND trim(folder) != ''",
            )?
        };
        Ok(BackupInfo {
            snippets,
            folders,
            schema,
        })
    }

    fn tables(db: &Connection) -> Result<Vec<String>> {
        let mut tables = Vec::new();
        Self::untrusted_rows(
            db,
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
            |r| {
                tables.push(text(r, 0));
                Ok(())
            },
        )?;
        Ok(tables)
    }

    /// `type|name|table|sql` for every schema object, SQL whitespace-normalised.
    pub(crate) fn schema_objects(db: &Connection) -> Result<Vec<String>> {
        let mut out = Vec::new();
        Self::untrusted_rows(
            db,
            "SELECT type, name, tbl_name, coalesce(sql, '') FROM sqlite_master ORDER BY type, name",
            |r| {
                let sql = text(r, 3).split_whitespace().collect::<Vec<_>>().join(" ");
                out.push([text(r, 0), text(r, 1), text(r, 2), sql].join("|"));
                Ok(())
            },
        )?;
        Ok(out)
    }

    /// What Keyloom's own migrations create for `version`, built in memory with this SQLite.
    pub(crate) fn reference_schema(version: i64) -> Result<Vec<String>> {
        let mem = Connection::open_in_memory().map_err(|_| StoreError::Sqlite {
            code: SQLITE_CANTOPEN,
            message: "cannot open an in-memory database".into(),
        })?;
        for sql in MIGRATIONS.iter().take(version.max(0) as usize) {
            mem.execute_batch(sql).map_err(raw_sqlite)?;
        }
        Self::schema_objects(&mem)
    }

    pub(crate) fn untrusted_rows(
        db: &Connection,
        sql: &str,
        mut body: impl FnMut(&Row) -> Result<()>,
    ) -> Result<()> {
        let mut st = db.prepare(sql).map_err(Self::untrusted_error)?;
        let mut rows = st.query([]).map_err(Self::untrusted_error)?;
        while let Some(r) = rows.next().map_err(Self::untrusted_error)? {
            body(r)?;
        }
        Ok(())
    }

    pub(crate) fn untrusted_int(db: &Connection, sql: &str) -> Result<i64> {
        let mut value = 0;
        Self::untrusted_rows(db, sql, |r| {
            value = int(r, 0);
            Ok(())
        })?;
        Ok(value)
    }

    pub(crate) fn untrusted_error(e: rusqlite::Error) -> StoreError {
        let (code, m) = sqlite_parts(&e);
        match code & 0xFF {
            SQLITE_CORRUPT | SQLITE_NOTADB => StoreError::Corrupt(m),
            SQLITE_TOOBIG => StoreError::Invalid(format!(
                "the backup holds a value larger than {} KB",
                Self::MAX_BACKUP_VALUE_BYTES / 1024
            )),
            _ => StoreError::Invalid(format!("not a usable Keyloom backup: {m}")),
        }
    }

    // MARK: trusted copy

    /// Creates the backup's schema version with Keyloom's migrations in `temp`, copies every table's rows value by
    /// value (sync triggers silenced, as when applying remote changes), migrates to the current schema, erases
    /// tombstone contents and gives the copy a fresh sync identity. One transaction: nothing half-built is committed.
    pub(crate) fn build_trusted_copy(source: &Connection, schema: i64, temp: &Path) -> Result<()> {
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_NOFOLLOW
            | OpenFlags::SQLITE_OPEN_FULL_MUTEX;
        let dest = Connection::open_with_flags(temp, flags).map_err(|e| StoreError::Sqlite {
            code: SQLITE_CANTOPEN,
            message: sqlite_parts(&e).1,
        })?;
        let exec = |sql: &str| {
            dest.execute_batch(sql).map_err(|e| {
                StoreError::Invalid(format!("backup rejected: {}", sqlite_parts(&e).1))
            })
        };
        exec("PRAGMA journal_mode = DELETE; PRAGMA secure_delete = ON; BEGIN IMMEDIATE")?;
        let schema = schema.max(0) as usize;
        for sql in MIGRATIONS.iter().take(schema) {
            exec(sql)?;
        }
        if schema >= 3 {
            exec("INSERT INTO meta (key, value) VALUES ('sync_applying', '1')")?;
        }
        for table in Self::tables(&dest)? {
            Self::copy_rows(&table, source, &dest)?;
        }
        if schema >= 3 {
            exec("INSERT OR REPLACE INTO meta (key, value) VALUES ('sync_applying', '1')")?; // copied meta may lack it
        }
        for sql in MIGRATIONS.iter().skip(schema) {
            exec(sql)?;
        }
        exec(&format!(
            "PRAGMA user_version = {};
            UPDATE snippets SET name = '', content = '', description = NULL, folder = NULL, folder_id = NULL WHERE deleted = 1;
            UPDATE variables SET value = '' WHERE deleted = 1;
            DELETE FROM meta WHERE key = 'sync_applying';
            INSERT OR REPLACE INTO meta (key, value) VALUES ('device_id', lower(hex(randomblob(16))));
            COMMIT",
            MIGRATIONS.len()
        ))
    }

    /// Fixed column lists from the trusted schema; values are bound, never interpolated. STRICT tables reject wrong
    /// types.
    pub(crate) fn copy_rows(table: &str, source: &Connection, dest: &Connection) -> Result<()> {
        let mut columns = Vec::new();
        Self::untrusted_rows(dest, &format!("PRAGMA table_info(\"{table}\")"), |r| {
            columns.push(format!("\"{}\"", text(r, 1)));
            Ok(())
        })?;
        let list = columns.join(", ");
        let marks = vec!["?"; columns.len()].join(", ");
        let mut insert = dest
            .prepare(&format!(
                "INSERT OR REPLACE INTO \"{table}\" ({list}) VALUES ({marks})"
            ))
            .map_err(raw_sqlite)?;
        let mut count = 0i64;
        Self::untrusted_rows(source, &format!("SELECT {list} FROM \"{table}\""), |row| {
            count += 1;
            if count > Self::MAX_BACKUP_ROWS {
                return Err(StoreError::Invalid(format!(
                    "the backup's {table} table has more than {} rows",
                    Self::MAX_BACKUP_ROWS
                )));
            }
            let mut values = Vec::with_capacity(columns.len());
            for i in 0..columns.len() {
                values.push(ToSqlOutput::Borrowed(
                    row.get_ref(i).map_err(Self::untrusted_error)?,
                ));
            }
            insert
                .execute(rusqlite::params_from_iter(values))
                .map_err(|e| {
                    StoreError::Invalid(format!(
                        "backup rejected ({table}): {}",
                        sqlite_parts(&e).1
                    ))
                })?;
            Ok(())
        })
    }

    /// The same rules an import or a sync apply enforces, on every live record of a freshly built copy.
    pub(crate) fn validate_restored_records(&self) -> Result<()> {
        let reject = |m: String| StoreError::Invalid(format!("backup rejected: {m}"));
        for table in ["snippets", "folders"] {
            for id in self.query(&format!("SELECT id FROM {table}"), [], |r| text(r, 0))? {
                if parse_uuid(&id).map(|u| uuid_string(&u)).as_deref() != Some(id.as_str()) {
                    return Err(reject(format!(
                        "invalid {table} id “{}”",
                        rules::prefix(&id, 40)
                    )));
                }
            }
        }
        for s in self.all()? {
            self.validate(&s).map_err(|e| reject(e.to_string()))?;
        }
        for f in self.folders()? {
            if let Some(p) = rules::folder_name_problem(&f.name) {
                return Err(reject(p));
            }
        }
        let variables = self.variable_entries()?;
        if variables.len() > SnippetArchive::MAX_VARIABLES {
            return Err(reject(format!(
                "more than {} variables",
                SnippetArchive::MAX_VARIABLES
            )));
        }
        for v in &variables {
            Self::check_variable(&v.name, Some(&v.value))?;
        }
        for (name, _) in self.counters()? {
            if !rules::is_valid_template_name(&name) {
                return Err(reject(format!(
                    "invalid counter name “{}”",
                    rules::prefix(&name, 40)
                )));
            }
        }
        for app in self.excluded_apps()? {
            let problem = Self::bundle_id_problem(&app.bundle_id).or_else(|| {
                (rules::char_count(&app.name) > rules::MAX_NAME_LENGTH)
                    .then(|| "app name too long".to_string())
            });
            if let Some(p) = problem {
                return Err(reject(p));
            }
        }
        for p in self.peers()? {
            if !Self::is_valid_device_id(&p.device_id) {
                return Err(reject("invalid sync device id".into()));
            }
        }
        Ok(())
    }
}
