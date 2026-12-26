//! Port of `ReadOnlyStoreTests.swift`: read-only opens never change the file (bytes, schema, mtime), never create it,
//! and writes that migrate keep the original.

use super::*;
use sha2::{Digest, Sha256};

const V1_ROWS: &str = "INSERT INTO snippets (id, name, shortcut, content, description, folder, trigger, enabled, created_at, modified_at, revision, device_id, deleted) VALUES
      ('11111111-1111-1111-1111-111111111111', 'Sig', ';sig', 'Best, Ann', 'mail', 'Work', 'immediate', 1, 1000, 2000, 7, 'old', 0),
      ('22222222-2222-2222-2222-222222222222', 'Addr', ';addr', 'Main St 1', NULL, NULL, 'delimiter', 0, 1100, 2100, 2, 'old', 0)";

const V2_ROWS: &str = "INSERT INTO folders (id, name, created_at, modified_at, revision, device_id, deleted) VALUES
      ('AAAAAAAA-0000-0000-0000-000000000001', 'Work', 10, 20, 3, 'dev', 0);
    INSERT INTO snippets (id, name, shortcut, content, description, folder_id, is_template, trigger, enabled, created_at, modified_at, revision, device_id, deleted) VALUES
      ('11111111-1111-1111-1111-111111111111', 'Inv', ';inv', 'Invoice #{counter:invoice}', NULL, 'AAAAAAAA-0000-0000-0000-000000000001', 1, 'immediate', 1, 1, 2, 5, 'dev', 0),
      ('22222222-2222-2222-2222-222222222222', 'Addr', ';addr', 'Main St 1', NULL, NULL, 0, 'delimiter', 1, 1, 2, 1, 'dev', 0);
    INSERT INTO counters VALUES ('invoice', 1041, 5);
    INSERT INTO variables VALUES ('client', 'ACME', 5)";

#[derive(Debug, PartialEq, Eq)]
struct Fingerprint {
    sha256: Vec<u8>,
    mtime: std::time::SystemTime,
    schema: Option<i64>,
    siblings: Vec<String>,
}

fn fingerprint(url: &Path) -> Fingerprint {
    Fingerprint {
        sha256: Sha256::digest(std::fs::read(url).unwrap()).to_vec(),
        mtime: std::fs::metadata(url).unwrap().modified().unwrap(),
        schema: scalar(url, "PRAGMA user_version"),
        siblings: names_in(url.parent().unwrap()),
    }
}

fn rows(version: usize) -> &'static str {
    if version == 1 { V1_ROWS } else { V2_ROWS }
}

/// Every read API the CLI's read-only commands use, plus a backup (into another directory).
fn exercise_reads(url: &Path) -> (Vec<Snippet>, PathBuf) {
    let store = SnippetStore::open_mode(url, OpenMode::ReadOnly).unwrap();
    let all = store.all().unwrap();
    store.all_in_folder("Work").unwrap();
    store.find(";addr").unwrap();
    store.find("11111111-1111-1111-1111-111111111111").unwrap();
    store.search("main").unwrap();
    store.counts().unwrap();
    store.index_entries().unwrap();
    store.snippet_bodies(&set(&[";addr"])).unwrap();
    store.folders().unwrap();
    store.counters().unwrap();
    store.variables().unwrap();
    store.variable_entries().unwrap();
    store.excluded_apps().unwrap();
    store.conflicts().unwrap();
    store.peers().unwrap();
    store.sync_device_name().unwrap();
    store.latest_local_sequence().unwrap();
    store
        .export_archive(None, true, &set(&["client"]), true)
        .unwrap();
    assert!(store.insert(&snippet("x", ";new", "x")).is_err()); // query_only
    assert!(store.set_counter("c", Some(1)).is_err());
    let backup = temp_db();
    std::fs::create_dir_all(backup.parent().unwrap()).unwrap();
    store.backup(&backup, false, false).unwrap();
    (all, backup)
}

#[test]
fn read_only_open_leaves_an_old_database_untouched() {
    for version in [1, 2] {
        let url = old_database(version, rows(version));
        let before = fingerprint(&url);
        let (all, backup) = exercise_reads(&url);
        assert_eq!(fingerprint(&url), before); // bytes, mtime, schema, no journal/backup copy next to it
        // Reads are mapped through the in-memory upgrade: folder names come back for v1 (`folder`) and v2 (folder_id).
        let expected = [";addr", if version == 1 { ";sig" } else { ";inv" }];
        assert_eq!(
            all.iter().map(|s| s.shortcut.as_str()).collect::<Vec<_>>(),
            expected
        );
        assert_eq!(all.last().unwrap().folder.as_deref(), Some("Work"));
        // The backup is a copy of the file's own schema, unchanged.
        assert_eq!(scalar(&backup, "PRAGMA user_version"), Some(version as i64));
        let info = SnippetStore::validate_backup(&backup).unwrap();
        assert!(
            info.schema == version as i64 && info.snippets == 2 && info.folders == 1,
            "{info:?}"
        );
        assert_eq!(mode_of(&backup), 0o600);
    }
}

#[test]
fn read_only_open_of_a_current_database_changes_nothing_and_backup_still_drops_sensitive_variables()
{
    let url = temp_db();
    {
        let s = open(&url);
        let mut a = snippet("a", ";a", "x");
        a.folder = Some("Work".into());
        s.insert(&a).unwrap();
        s.set_variable("client", Some("ACME")).unwrap();
        s.set_variable("token", Some("s3cret")).unwrap();
        s.set_variable_flags("token", false, true).unwrap();
    }
    let before = fingerprint(&url);
    let (_, backup) = exercise_reads(&url);
    assert_eq!(fingerprint(&url), before);
    let copy = SnippetStore::open_mode(&backup, OpenMode::ReadOnly).unwrap();
    assert_eq!(
        copy.variable_entries()
            .unwrap()
            .into_iter()
            .map(|v| v.name)
            .collect::<Vec<_>>(),
        ["client"]
    );
}

#[test]
fn scratch_copy_accepts_writes_without_touching_the_file() {
    let url = old_database(1, V1_ROWS);
    let before = fingerprint(&url);
    let mut store = SnippetStore::open_mode(&url, OpenMode::ScratchCopy).unwrap();
    store
        .import_snippets(&[snippet("n", ";n", "x")], &[], false)
        .unwrap();
    assert_eq!(store.all().unwrap().len(), 3);
    store.close();
    assert_eq!(fingerprint(&url), before);
}

#[test]
fn read_only_never_creates_a_missing_database() {
    let url = temp_db();
    let dir = url.parent().unwrap();
    assert!(SnippetStore::open_mode(&url, OpenMode::ReadOnly).is_err());
    assert!(!dir.exists());
    std::fs::create_dir_all(dir).unwrap();
    match SnippetStore::open_mode(&url, OpenMode::ReadOnly) {
        Err(StoreError::NotFound(m)) => assert!(m.contains("no database yet")),
        other => panic!("opened a missing database: {:?}", other.err()),
    }
    assert!(!url.exists());
    // A dry run with no database checks against an empty one and still creates nothing.
    let mut scratch = SnippetStore::open_mode(&url, OpenMode::ScratchCopy).unwrap();
    scratch
        .import_snippets(&[snippet("n", ";n", "x")], &[], false)
        .unwrap();
    scratch.close();
    assert!(names_in(dir).is_empty());
}

#[test]
fn read_only_refuses_a_newer_schema_without_changing_it() {
    let url = old_database(3, "SELECT 1");
    sql(&url, "PRAGMA user_version = 99");
    let before = fingerprint(&url);
    assert_eq!(
        SnippetStore::open_mode(&url, OpenMode::ReadOnly).err(),
        Some(StoreError::NewerSchema {
            found: 99,
            supported: SnippetStore::SCHEMA_VERSION
        })
    );
    assert_eq!(fingerprint(&url), before);
}

#[test]
fn migration_on_write_keeps_the_original() {
    for version in [1, 2] {
        let url = old_database(version, rows(version));
        let mut store = open(&url);
        let kept = store.kept_before_migration().unwrap().to_path_buf();
        let prefix = format!("keyloom.sqlite3.before-v{}-", SnippetStore::SCHEMA_VERSION);
        assert!(
            kept.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with(&prefix)
        );
        assert_eq!(
            store.current_schema_version().unwrap(),
            SnippetStore::SCHEMA_VERSION
        );
        assert_eq!(store.file_schema_version(), SnippetStore::SCHEMA_VERSION);
        assert_eq!(scalar(&kept, "PRAGMA user_version"), Some(version as i64));
        assert_eq!(mode_of(&kept), 0o600);
        assert_eq!(SnippetStore::validate_backup(&kept).unwrap().snippets, 2);
        if version == 2 {
            // sensitive-free schema: variables copied as they were
            let ro = SnippetStore::open_mode(&kept, OpenMode::ReadOnly).unwrap();
            assert_eq!(
                ro.variables().unwrap(),
                [("client".to_string(), "ACME".to_string())].into()
            );
        }
        store.close();
        // Already current: no second copy.
        assert!(open(&url).kept_before_migration().is_none());
        let copies = names_in(url.parent().unwrap())
            .into_iter()
            .filter(|n| n.contains(".before-v"))
            .count();
        assert_eq!(copies, 1);
    }
}
