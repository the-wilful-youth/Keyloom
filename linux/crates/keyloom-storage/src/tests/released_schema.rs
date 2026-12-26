//! Port of `ReleasedSchemaTests.swift`: released schemas, pinned. Every other test builds old databases (and restore
//! builds its reference schema) from the live `MIGRATIONS`, so an edit to an old migration would pass them all yet
//! reject every real released database and backup. These tests build databases from a frozen copy of the DDL that
//! v1.0.0-beta.1 and beta.2 shipped on macOS (verbatim). Temp directories only.

use super::*;

/// Schemas v1–v3 as released. Never edit: released schemas are immutable; change the schema with a new migration.
const RELEASED_MIGRATIONS: [&str; 3] = [
    // v1
    r#"CREATE TABLE snippets (
  id TEXT PRIMARY KEY NOT NULL,
  name TEXT NOT NULL,
  shortcut TEXT NOT NULL,
  content TEXT NOT NULL,
  description TEXT,
  folder TEXT,
  trigger TEXT NOT NULL DEFAULT 'immediate' CHECK (trigger IN ('immediate','delimiter')),
  enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0,1)),
  created_at INTEGER NOT NULL,
  modified_at INTEGER NOT NULL,
  revision INTEGER NOT NULL DEFAULT 1,
  device_id TEXT NOT NULL,
  deleted INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0,1))
) STRICT;
CREATE UNIQUE INDEX snippets_live_shortcut ON snippets(shortcut) WHERE deleted = 0;
CREATE INDEX snippets_live_folder ON snippets(folder) WHERE deleted = 0;
CREATE TABLE meta (key TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL) STRICT;
INSERT INTO meta (key, value) VALUES ('device_id', lower(hex(randomblob(16))));
"#,
    // v2
    r#"CREATE TABLE folders (
  id TEXT PRIMARY KEY NOT NULL,
  name TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  modified_at INTEGER NOT NULL,
  revision INTEGER NOT NULL DEFAULT 1,
  device_id TEXT NOT NULL,
  deleted INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0,1))
) STRICT;
CREATE UNIQUE INDEX folders_live_name ON folders(name COLLATE NOCASE) WHERE deleted = 0;
INSERT INTO folders (id, name, created_at, modified_at, revision, device_id)
  SELECT upper(hex(randomblob(4)) || '-' || hex(randomblob(2)) || '-' || hex(randomblob(2)) || '-' ||
               hex(randomblob(2)) || '-' || hex(randomblob(6))),
         min(trim(folder)), CAST(unixepoch('subsec') * 1000 AS INTEGER), CAST(unixepoch('subsec') * 1000 AS INTEGER), 1,
         (SELECT value FROM meta WHERE key = 'device_id')
  FROM snippets WHERE deleted = 0 AND folder IS NOT NULL AND trim(folder) != ''
  GROUP BY trim(folder) COLLATE NOCASE;
ALTER TABLE snippets ADD COLUMN folder_id TEXT;
ALTER TABLE snippets ADD COLUMN is_template INTEGER NOT NULL DEFAULT 0 CHECK (is_template IN (0,1));
UPDATE snippets SET folder_id = (SELECT f.id FROM folders f WHERE f.name = trim(snippets.folder) COLLATE NOCASE)
  WHERE deleted = 0 AND folder IS NOT NULL AND trim(folder) != '';
UPDATE snippets SET folder = NULL;
DROP INDEX snippets_live_folder;
CREATE INDEX snippets_live_folder_id ON snippets(folder_id) WHERE deleted = 0;
CREATE TABLE counters (name TEXT PRIMARY KEY NOT NULL, value INTEGER NOT NULL, modified_at INTEGER NOT NULL) STRICT;
CREATE TABLE variables (name TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL, modified_at INTEGER NOT NULL) STRICT;
"#,
    // v3
    r#"CREATE TABLE excluded_apps (bundle_id TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL, added_at INTEGER NOT NULL) STRICT;
ALTER TABLE variables ADD COLUMN synced INTEGER NOT NULL DEFAULT 0 CHECK (synced IN (0,1));
ALTER TABLE variables ADD COLUMN sensitive INTEGER NOT NULL DEFAULT 0 CHECK (sensitive IN (0,1));
ALTER TABLE variables ADD COLUMN revision INTEGER NOT NULL DEFAULT 1;
ALTER TABLE variables ADD COLUMN device_id TEXT NOT NULL DEFAULT '';
ALTER TABLE variables ADD COLUMN deleted INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0,1));
UPDATE variables SET device_id = (SELECT value FROM meta WHERE key = 'device_id');
CREATE TABLE sync_log (seq INTEGER PRIMARY KEY AUTOINCREMENT, kind TEXT NOT NULL, record_id TEXT NOT NULL,
  revision INTEGER NOT NULL, at INTEGER NOT NULL) STRICT;
CREATE TABLE sync_state (kind TEXT NOT NULL, record_id TEXT NOT NULL, synced_revision INTEGER NOT NULL, synced_hash TEXT NOT NULL,
  PRIMARY KEY (kind, record_id)) STRICT;
CREATE TABLE sync_peers (device_id TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL, last_sequence INTEGER NOT NULL DEFAULT 0,
  last_seen INTEGER, removed INTEGER NOT NULL DEFAULT 0 CHECK (removed IN (0,1))) STRICT;
CREATE TABLE sync_conflicts (id TEXT PRIMARY KEY NOT NULL, kind TEXT NOT NULL, record_id TEXT NOT NULL, local_json TEXT,
  remote_json TEXT, remote_revision INTEGER NOT NULL, remote_hash TEXT NOT NULL, detected_at INTEGER NOT NULL,
  resolved INTEGER NOT NULL DEFAULT 0 CHECK (resolved IN (0,1))) STRICT;
CREATE INDEX sync_conflicts_record ON sync_conflicts(kind, record_id);
CREATE TRIGGER snippets_sync_insert AFTER INSERT ON snippets
  WHEN NOT EXISTS (SELECT 1 FROM meta WHERE key = 'sync_applying')
  BEGIN INSERT INTO sync_log (kind, record_id, revision, at)
    VALUES ('snippet', NEW.id, NEW.revision, CAST(unixepoch('subsec') * 1000 AS INTEGER)); END;
CREATE TRIGGER snippets_sync_update AFTER UPDATE ON snippets
  WHEN NEW.revision IS NOT OLD.revision AND NOT EXISTS (SELECT 1 FROM meta WHERE key = 'sync_applying')
  BEGIN INSERT INTO sync_log (kind, record_id, revision, at)
    VALUES ('snippet', NEW.id, NEW.revision, CAST(unixepoch('subsec') * 1000 AS INTEGER)); END;
CREATE TRIGGER folders_sync_insert AFTER INSERT ON folders
  WHEN NOT EXISTS (SELECT 1 FROM meta WHERE key = 'sync_applying')
  BEGIN INSERT INTO sync_log (kind, record_id, revision, at)
    VALUES ('folder', NEW.id, NEW.revision, CAST(unixepoch('subsec') * 1000 AS INTEGER)); END;
CREATE TRIGGER folders_sync_update AFTER UPDATE ON folders
  WHEN NEW.revision IS NOT OLD.revision AND NOT EXISTS (SELECT 1 FROM meta WHERE key = 'sync_applying')
  BEGIN INSERT INTO sync_log (kind, record_id, revision, at)
    VALUES ('folder', NEW.id, NEW.revision, CAST(unixepoch('subsec') * 1000 AS INTEGER)); END;
CREATE TRIGGER variables_sync_insert AFTER INSERT ON variables
  WHEN NEW.synced = 1 AND NEW.sensitive = 0 AND NOT EXISTS (SELECT 1 FROM meta WHERE key = 'sync_applying')
  BEGIN INSERT INTO sync_log (kind, record_id, revision, at)
    VALUES ('variable', NEW.name, NEW.revision, CAST(unixepoch('subsec') * 1000 AS INTEGER)); END;
CREATE TRIGGER variables_sync_update AFTER UPDATE ON variables
  WHEN NEW.synced = 1 AND NEW.sensitive = 0 AND (NEW.revision IS NOT OLD.revision OR OLD.synced = 0 OR OLD.sensitive = 1)
    AND NOT EXISTS (SELECT 1 FROM meta WHERE key = 'sync_applying')
  BEGIN INSERT INTO sync_log (kind, record_id, revision, at)
    VALUES ('variable', NEW.name, NEW.revision, CAST(unixepoch('subsec') * 1000 AS INTEGER)); END;
CREATE TRIGGER snippets_erase_conflicts AFTER UPDATE OF deleted ON snippets WHEN NEW.deleted = 1
  BEGIN UPDATE sync_conflicts SET local_json = NULL, remote_json = NULL, resolved = 1 WHERE kind = 'snippet' AND record_id = NEW.id; END;
CREATE TRIGGER folders_erase_conflicts AFTER UPDATE OF deleted ON folders WHEN NEW.deleted = 1
  BEGIN UPDATE sync_conflicts SET local_json = NULL, remote_json = NULL, resolved = 1 WHERE kind = 'folder' AND record_id = NEW.id; END;
CREATE TRIGGER variables_erase_conflicts AFTER UPDATE OF deleted ON variables WHEN NEW.deleted = 1
  BEGIN UPDATE sync_conflicts SET local_json = NULL, remote_json = NULL, resolved = 1 WHERE kind = 'variable' AND record_id = NEW.name; END;
CREATE TRIGGER variables_erase_conflicts_on_delete AFTER DELETE ON variables
  BEGIN UPDATE sync_conflicts SET local_json = NULL, remote_json = NULL, resolved = 1 WHERE kind = 'variable' AND record_id = OLD.name; END;
INSERT INTO sync_log (kind, record_id, revision, at)
  SELECT 'folder', id, revision, CAST(unixepoch('subsec') * 1000 AS INTEGER) FROM folders ORDER BY rowid;
INSERT INTO sync_log (kind, record_id, revision, at)
  SELECT 'snippet', id, revision, CAST(unixepoch('subsec') * 1000 AS INTEGER) FROM snippets ORDER BY rowid;
"#,
];

const WORK: &str = "AAAAAAAA-0000-0000-0000-000000000001";

const V1_DATA: &str = "INSERT INTO snippets (id, name, shortcut, content, description, folder, trigger, enabled, created_at, modified_at, revision, device_id, deleted) VALUES
      ('11111111-1111-1111-1111-111111111111', 'Sig', ';sig', 'Best, Ann', 'mail', 'Work', 'immediate', 1, 1000, 2000, 7, 'old', 0),
      ('22222222-2222-2222-2222-222222222222', 'Addr', ';addr', 'Main St 1', NULL, NULL, 'delimiter', 0, 1100, 2100, 2, 'old', 0),
      ('33333333-3333-3333-3333-333333333333', 'Gone', ';gone', 'erased', NULL, NULL, 'immediate', 1, 1, 1, 3, 'old', 1);";

fn v2_data() -> String {
    format!(
        "INSERT INTO folders (id, name, created_at, modified_at, revision, device_id, deleted) VALUES
      ('{WORK}', 'Work', 10, 20, 3, 'dev', 0),
      ('AAAAAAAA-0000-0000-0000-000000000002', 'Old', 10, 30, 2, 'dev', 1);
    INSERT INTO snippets (id, name, shortcut, content, description, folder_id, is_template, trigger, enabled, created_at, modified_at, revision, device_id, deleted) VALUES
      ('11111111-1111-1111-1111-111111111111', 'Inv', ';inv', 'Invoice #{{counter:invoice}}', NULL, '{WORK}', 1, 'immediate', 1, 1, 2, 5, 'dev', 0),
      ('22222222-2222-2222-2222-222222222222', 'Addr', ';addr', 'Main St 1', NULL, NULL, 0, 'delimiter', 1, 1, 2, 1, 'dev', 0),
      ('33333333-3333-3333-3333-333333333333', 'Gone', ';gone', 'erased', NULL, NULL, 0, 'immediate', 1, 1, 1, 3, 'dev', 1);
    INSERT INTO counters VALUES ('invoice', 1041, 5);
    INSERT INTO variables VALUES ('client', 'ACME', 5), ('token', 's3cr3t', 6);"
    )
}

/// After v3: a synced and a sensitive variable, a user exclusion.
const V3_DATA: &str = "UPDATE variables SET synced = 1 WHERE name = 'client';
    UPDATE variables SET sensitive = 1 WHERE name = 'token';
    INSERT INTO excluded_apps VALUES ('com.example.editor', 'Editor', 7);";

fn fresh_dir() -> PathBuf {
    temp_dir()
}

/// A database of `version` built only from the released DDL, holding that version's representative data; `extra`
/// runs before `user_version` is set.
fn released_database(version: usize, url: &Path, extra: &str) {
    let db = raw(url);
    db.execute_batch(RELEASED_MIGRATIONS[0]).unwrap();
    if version == 1 {
        db.execute_batch(V1_DATA).unwrap();
    }
    if version >= 2 {
        db.execute_batch(RELEASED_MIGRATIONS[1]).unwrap();
        db.execute_batch(&v2_data()).unwrap();
    }
    if version >= 3 {
        db.execute_batch(RELEASED_MIGRATIONS[2]).unwrap();
        db.execute_batch(V3_DATA).unwrap();
    }
    db.execute_batch(&format!("{extra}\nPRAGMA user_version = {version};"))
        .unwrap();
}

/// The representative data, read back through the current schema.
fn expect_data(store: &SnippetStore, version: usize) {
    let all = store.all().unwrap();
    assert_eq!(store.counts().unwrap().tombstones, 1);
    let shortcuts: Vec<&str> = all.iter().map(|s| s.shortcut.as_str()).collect();
    if version == 1 {
        assert_eq!(shortcuts, [";addr", ";sig"]);
        assert_eq!(
            all.iter().map(|s| s.folder.as_deref()).collect::<Vec<_>>(),
            [None, Some("Work")]
        );
        assert!(all[0].trigger == keyloom_core::Trigger::Delimiter && !all[0].enabled);
        assert_eq!(
            store
                .folders()
                .unwrap()
                .into_iter()
                .map(|f| f.name)
                .collect::<Vec<_>>(),
            ["Work"]
        );
        return;
    }
    assert_eq!(shortcuts, [";addr", ";inv"]);
    assert!(all[1].folder.as_deref() == Some("Work") && all[1].is_template && all[1].revision == 5);
    assert_eq!(
        store
            .folders()
            .unwrap()
            .into_iter()
            .map(|f| f.name)
            .collect::<Vec<_>>(),
        ["Work"]
    );
    assert_eq!(store.counter_value("invoice").unwrap(), 1041);
    assert_eq!(
        store.variable_entries().unwrap(),
        [
            VariableEntry::with_flags("client", "ACME", version >= 3, false),
            VariableEntry::with_flags("token", "s3cr3t", false, version >= 3)
        ]
    );
    if version >= 3 {
        assert!(
            store
                .excluded_apps()
                .unwrap()
                .iter()
                .any(|a| a.bundle_id == "com.example.editor")
        );
    }
}

// MARK: G1: released schemas stay accepted

#[test]
fn released_migrations_are_frozen() {
    // Released schemas are immutable: real databases and backups were made by exactly this DDL.
    assert_eq!(
        &crate::migrations::MIGRATIONS[..RELEASED_MIGRATIONS.len()],
        &RELEASED_MIGRATIONS[..]
    );
}

/// G1 + G5: a database made by a released build validates as a backup, restores with every record kind, and opens
/// read-write (migrating in place) with its data intact.
#[test]
fn released_database_validates_restores_and_opens() {
    for version in [1, 2, 3] {
        let d = fresh_dir();
        let released = d.join("released.sqlite3");
        released_database(version, &released, "");
        assert_eq!(
            SnippetStore::validate_backup(&released).unwrap(),
            BackupInfo {
                snippets: 2,
                folders: 1,
                schema: version as i64
            }
        );

        let live = fresh_dir().join("keyloom.sqlite3");
        open(&live)
            .insert(&snippet("l", ";live", "replaced"))
            .unwrap();
        let kept = SnippetStore::restore(&released, &live).unwrap();
        assert_eq!(
            open(&kept)
                .all()
                .unwrap()
                .into_iter()
                .map(|s| s.shortcut)
                .collect::<Vec<_>>(),
            [";live"]
        );
        let restored = open(&live);
        assert_eq!(
            restored.current_schema_version().unwrap(),
            SnippetStore::SCHEMA_VERSION
        );
        expect_data(&restored, version);

        let opened = open(&released);
        assert_eq!(
            opened.current_schema_version().unwrap(),
            SnippetStore::SCHEMA_VERSION
        );
        assert_eq!(
            opened.kept_before_migration().is_some(),
            (version as i64) < SnippetStore::SCHEMA_VERSION
        );
        expect_data(&opened, version);
    }
}

// MARK: G3: a failing migration rolls back

#[test]
fn migration_failing_midway_rolls_back_and_keeps_the_original() {
    let d = fresh_dir();
    let url = d.join("keyloom.sqlite3");
    // A table v3 creates late already exists: the v3 DDL fails after creating excluded_apps, altering variables and
    // creating three sync tables, all of which must roll back.
    released_database(2, &url, "CREATE TABLE sync_conflicts (x TEXT) STRICT;");
    assert!(SnippetStore::open(&url).is_err());
    assert_eq!(scalar(&url, "PRAGMA user_version"), Some(2));
    assert_eq!(
        scalar(
            &url,
            "SELECT count(*) FROM sqlite_master WHERE name IN ('excluded_apps', 'sync_log', 'sync_state', 'sync_peers')"
        ),
        Some(0)
    );
    assert_eq!(
        scalar(&url, "SELECT count(*) FROM pragma_table_info('variables')"),
        Some(3)
    ); // no v3 columns
    assert!(
        scalar(&url, "SELECT count(*) FROM snippets") == Some(3)
            && scalar(&url, "SELECT count(*) FROM folders") == Some(2)
    );
    assert_eq!(
        scalar(&url, "SELECT value FROM counters WHERE name = 'invoice'"),
        Some(1041)
    );
    assert!(integrity_ok(&url));
    let names = names_in(&d);
    assert!(!names.iter().any(|n| n.ends_with("-journal")));
    let copies: Vec<_> = names
        .iter()
        .filter(|n| n.starts_with("keyloom.sqlite3.before-v3-"))
        .collect();
    assert_eq!(copies.len(), 1);
    let kept = d.join(copies[0]);
    assert!(integrity_ok(&kept) && scalar(&kept, "PRAGMA user_version") == Some(2));
    assert_eq!(scalar(&kept, "SELECT count(*) FROM snippets"), Some(3));
}

// MARK: G6: salvage of released v1/v2 databases

#[test]
fn salvage_recovers_snippets_from_a_damaged_released_database() {
    for version in [1, 2] {
        let d = fresh_dir();
        let url = d.join("keyloom.sqlite3");
        let folder_value = if version == 1 {
            "'Even'".to_string()
        } else {
            format!("'{WORK}'")
        };
        let folder_column = if version == 1 { "folder" } else { "folder_id" };
        let rename = if version == 2 {
            format!("UPDATE folders SET name = 'Even' WHERE id = '{WORK}';")
        } else {
            String::new()
        };
        released_database(
            version,
            &url,
            &format!(
                "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 299)
        INSERT INTO snippets (id, name, shortcut, content, {folder_column}, created_at, modified_at, device_id)
          SELECT printf('%08X-0000-4000-8000-000000000000', i), 'n', printf(';s%04d', i),
                 printf('row%04d', i) || replace(hex(zeroblob(100)), '0', 'x'), CASE WHEN i % 2 = 0 THEN {folder_value} END, 1, 1, 'd'
          FROM n;
        {rename}"
            ),
        );
        let mut bytes = std::fs::read(&url).unwrap();
        let page = 4096;
        assert_eq!(scalar(&url, "PRAGMA page_size"), Some(page as i64));
        let start = bytes.windows(7).position(|w| w == b"row0150").unwrap() / page * page;
        assert!(start > page);
        bytes[start..start + page].fill(0xFF);
        std::fs::write(&url, &bytes).unwrap();
        assert!(SnippetStore::open(&url).is_err());

        let saved: Vec<_> = SnippetStore::salvage(&url)
            .into_iter()
            .filter(|s| s.name == "n")
            .collect();
        assert!(
            saved.len() > 250 && saved.len() < 300,
            "v{version}: {}",
            saved.len()
        );
        assert!(
            saved
                .iter()
                .filter(|s| s.folder.as_deref() == Some("Even"))
                .count()
                > 100
        );
        assert!(saved.iter().all(|s| {
            (s.folder.as_deref() == Some("Even"))
                == (s.shortcut[2..].parse::<i64>().unwrap() % 2 == 0)
        }));
        if version == 2 {
            let extras = SnippetStore::salvage_extras(&url);
            assert_eq!(extras.folders, ["Even"]);
            assert_eq!(
                extras.variables,
                [
                    VariableEntry::new("client", "ACME"),
                    VariableEntry::new("token", "s3cr3t")
                ]
            );
            assert_eq!(extras.counters, [("invoice".to_string(), 1041)].into());
        }
    }
}

// MARK: G7: concurrent first opens of a v2 database

/// Whatever the interleaving: migrated once (v3, journal seeded once), data intact, every kept copy a valid database.
#[test]
fn concurrent_opens_of_a_released_v2_database_both_migrate_once() {
    for _ in 0..10 {
        let d = fresh_dir();
        let url = d.join("keyloom.sqlite3");
        released_database(2, &url, "");
        let handles: Vec<_> = (0..2)
            .map(|_| {
                let url = url.clone();
                std::thread::spawn(move || SnippetStore::open(&url).map(drop))
            })
            .collect();
        let failures: Vec<String> = handles
            .into_iter()
            .filter_map(|h| h.join().unwrap().err())
            .map(|e| e.to_string())
            .collect();
        // Regression: both opens used to race on the `.before-v3-<second>` name and the loser failed with EEXIST.
        assert!(failures.is_empty(), "{failures:?}");
        assert_eq!(scalar(&url, "PRAGMA user_version"), Some(3));
        let store = open(&url);
        expect_data(&store, 2);
        // Seeded once: two folder records and three snippet records in the journal, not twice that.
        assert_eq!(store.local_changes(0, 100).unwrap().len(), 5);
        let copies: Vec<_> = names_in(&d)
            .into_iter()
            .filter(|n| n.contains(".before-v3-"))
            .collect();
        assert!((1..=2).contains(&copies.len()), "{copies:?}");
        for c in copies {
            assert!(integrity_ok(&d.join(c)));
        }
    }
}
