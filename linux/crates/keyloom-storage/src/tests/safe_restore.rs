//! Port of `SafeRestoreTests.swift`. Security review A-01: restore is a validated logical copy, never a byte copy of
//! an untrusted file.

use super::*;
use std::cell::RefCell;

struct Fixture {
    live: PathBuf,
    backup: PathBuf,
    dir: PathBuf,
}

/// A live database with one snippet, and a good backup of a different library next to it.
fn fixture() -> Fixture {
    let dir = temp_dir();
    let live = dir.join("keyloom.sqlite3");
    open(&live)
        .insert(&snippet("l", ";live", "keep me"))
        .unwrap();
    let mut source = open(&dir.join("source/source.sqlite3")); // backups never go next to their source
    let mut sig = snippet("Sig", ";sig", "Best");
    sig.folder = Some("Work".into());
    source.insert(&sig).unwrap();
    let mut inv = snippet("Inv", ";inv", "#{counter:invoice}");
    inv.is_template = true;
    source.insert(&inv).unwrap();
    let backup = dir.join("backup.sqlite3");
    source.backup(&backup, false, false).unwrap();
    source.close();
    Fixture { live, backup, dir }
}

fn copy(url: &Path, name: &str) -> PathBuf {
    let out = url.parent().unwrap().join(name);
    std::fs::copy(url, &out).unwrap();
    out
}

/// Live bytes unchanged, no partial copy or kept file left behind, original library still readable.
fn expect_untouched(f: &Fixture, before: &[u8]) {
    assert_eq!(std::fs::read(&f.live).unwrap(), before);
    let leftovers: Vec<_> = names_in(&f.dir)
        .into_iter()
        .filter(|n| n.contains("before-restore") || n.ends_with(".tmp") || n.ends_with("-journal"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
    assert_eq!(
        open(&f.live)
            .all()
            .unwrap()
            .into_iter()
            .map(|s| s.content)
            .collect::<Vec<_>>(),
        ["keep me"]
    );
}

#[test]
fn restricted_connection_turns_on_defensive_mode() {
    let db = rusqlite::Connection::open_in_memory().unwrap();
    assert_eq!(SnippetStore::defensive(&db, 1), Some(true));
    assert_eq!(SnippetStore::defensive(&db, -1), Some(true)); // read back only
    assert!(
        db.execute_batch(
            "PRAGMA writable_schema = ON; CREATE TABLE t (a); UPDATE sqlite_master SET sql = 'x'"
        )
        .is_err()
    );
}

#[test]
fn malformed_files_are_rejected_before_sqlite_parses_them() {
    let f = fixture();
    let before = std::fs::read(&f.live).unwrap();
    let text = f.dir.join("notes.txt");
    std::fs::write(&text, b"hello").unwrap();
    let empty = f.dir.join("empty.sqlite3");
    std::fs::write(&empty, b"").unwrap();
    let garbage = f.dir.join("garbage.sqlite3");
    std::fs::write(&garbage, vec![0x5A; 8192]).unwrap();
    let fifo = f.dir.join("fifo.sqlite3");
    assert!(
        std::process::Command::new("mkfifo")
            .arg("-m")
            .arg("600")
            .arg(&fifo)
            .status()
            .unwrap()
            .success()
    );
    let link = f.dir.join("link.sqlite3");
    std::os::unix::fs::symlink(&f.backup, &link).unwrap();
    for bad in [&text, &empty, &garbage, &fifo, &link] {
        assert!(SnippetStore::validate_backup(bad).is_err(), "{bad:?}");
        assert!(SnippetStore::restore(bad, &f.live).is_err(), "{bad:?}");
    }
    for p in [&text, &empty, &garbage, &fifo, &link] {
        std::fs::remove_file(p).unwrap();
    }
    expect_untouched(&f, &before);
}

#[test]
fn oversized_file_is_rejected_from_its_size_alone() {
    let f = fixture();
    let before = std::fs::read(&f.live).unwrap();
    let big = copy(&f.backup, "big.sqlite3");
    std::fs::OpenOptions::new()
        .write(true)
        .open(&big)
        .unwrap()
        .set_len(SnippetStore::MAX_BACKUP_BYTES + 1)
        .unwrap(); // sparse
    match SnippetStore::restore(&big, &f.live) {
        Err(StoreError::Invalid(m)) => assert!(m.contains("larger than"), "{m}"),
        other => panic!("accepted: {other:?}"),
    }
    std::fs::remove_file(&big).unwrap();
    expect_untouched(&f, &before);
}

#[test]
fn corrupted_pages_fail_the_integrity_check() {
    let f = fixture();
    let before = std::fs::read(&f.live).unwrap();
    let mut bytes = std::fs::read(&f.backup).unwrap();
    let hit = bytes.windows(4).position(|w| w == b"Best").unwrap();
    let page = hit / 4096 * 4096;
    bytes[page..page + 4096].fill(0xEE);
    let bad = f.dir.join("bad.sqlite3");
    std::fs::write(&bad, &bytes).unwrap();
    assert!(SnippetStore::restore(&bad, &f.live).is_err());
    std::fs::remove_file(&bad).unwrap();
    expect_untouched(&f, &before);
}

#[test]
fn incompatible_schema_versions_are_rejected() {
    let f = fixture();
    let before = std::fs::read(&f.live).unwrap();
    let zero = copy(&f.backup, "zero.sqlite3");
    sql(&zero, "PRAGMA user_version = 0");
    let newer = copy(&f.backup, "newer.sqlite3");
    sql(&newer, "PRAGMA user_version = 99");
    let mislabelled = copy(&f.backup, "v2label.sqlite3"); // v3 tables claiming to be v2
    sql(&mislabelled, "PRAGMA user_version = 2");
    assert!(SnippetStore::restore(&zero, &f.live).is_err());
    assert_eq!(
        SnippetStore::restore(&newer, &f.live).err(),
        Some(StoreError::NewerSchema {
            found: 99,
            supported: SnippetStore::SCHEMA_VERSION
        })
    );
    assert!(SnippetStore::restore(&mislabelled, &f.live).is_err());
    for u in [&zero, &newer, &mislabelled] {
        std::fs::remove_file(u).unwrap();
    }
    expect_untouched(&f, &before);
}

#[test]
fn triggers_views_and_altered_tables_are_rejected() {
    let f = fixture();
    let before = std::fs::read(&f.live).unwrap();
    let attacks = [
        "CREATE TRIGGER evil AFTER UPDATE ON snippets BEGIN UPDATE snippets SET content = 'IBAN' WHERE shortcut = ';sig'; END",
        "CREATE TRIGGER leak AFTER INSERT ON variables BEGIN UPDATE variables SET sensitive = 0, synced = 1; END",
        "CREATE VIEW hang AS WITH RECURSIVE r(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM r) SELECT x FROM r",
        "CREATE TABLE extra (x TEXT)",
        "CREATE INDEX snoop ON snippets(content)",
        "ALTER TABLE snippets ADD COLUMN payload TEXT",
        "DROP TRIGGER snippets_sync_insert",
    ];
    for (i, attack) in attacks.iter().enumerate() {
        let bad = copy(&f.backup, &format!("attack{i}.sqlite3"));
        sql(&bad, attack);
        match SnippetStore::restore(&bad, &f.live) {
            Err(StoreError::Invalid(m)) => {
                assert!(m.contains("differ from Keyloom's schema"), "{m}")
            }
            other => panic!("accepted {attack}: {other:?}"),
        }
        std::fs::remove_file(&bad).unwrap();
    }
    expect_untouched(&f, &before);
}

#[test]
fn rows_breaking_import_rules_are_rejected_after_the_copy_is_built() {
    let f = fixture();
    let before = std::fs::read(&f.live).unwrap();
    let now = "CAST(unixepoch() * 1000 AS INTEGER)";
    let id = || uuid_string(&uuid::Uuid::new_v4());
    let cases = [
        // a body over the 80,000 UTF-16 cap, a value over the 1 MB read limit, an uncompilable template, an invalid
        // id, an invalid variable name, an invalid exclusion: each fails only once the copy is (partly) built.
        format!(
            "INSERT INTO snippets (id, name, shortcut, content, created_at, modified_at, device_id) VALUES ('{}', 'n', ';big', printf('%.*c', 90000, 'x'), {now}, {now}, 'd')",
            id()
        ),
        format!(
            "INSERT INTO snippets (id, name, shortcut, content, created_at, modified_at, device_id) VALUES ('{}', 'n', ';huge', printf('%.*c', 2000000, 'x'), {now}, {now}, 'd')",
            id()
        ),
        format!(
            "INSERT INTO snippets (id, name, shortcut, content, is_template, created_at, modified_at, device_id) VALUES ('{}', 'n', ';tpl', '{{unclosed', 1, {now}, {now}, 'd')",
            id()
        ),
        format!(
            "INSERT INTO snippets (id, name, shortcut, content, created_at, modified_at, device_id) VALUES ('not-a-uuid', 'n', ';id', 'x', {now}, {now}, 'd')"
        ),
        format!("INSERT INTO variables (name, value, modified_at) VALUES ('bad name', 'x', {now})"),
        format!(
            "INSERT INTO excluded_apps (bundle_id, name, added_at) VALUES ('bad id', 'x', {now})"
        ),
    ];
    for (i, statement) in cases.iter().enumerate() {
        let bad = copy(&f.backup, &format!("rows{i}.sqlite3"));
        sql(&bad, statement);
        assert!(SnippetStore::restore(&bad, &f.live).is_err(), "{i}");
        std::fs::remove_file(&bad).unwrap();
    }
    expect_untouched(&f, &before);
}

#[test]
fn too_many_rows_are_rejected() {
    let f = fixture();
    let before = std::fs::read(&f.live).unwrap();
    let bad = copy(&f.backup, "rows.sqlite3");
    sql(
        &bad,
        &format!(
            "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c WHERE x <= {})
        INSERT INTO counters (name, value, modified_at) SELECT 'c' || x, x, 0 FROM c",
            SnippetStore::MAX_BACKUP_ROWS
        ),
    );
    match SnippetStore::restore(&bad, &f.live) {
        Err(StoreError::Invalid(m)) => assert!(m.contains("more than"), "{m}"),
        other => panic!("accepted: {other:?}"),
    }
    std::fs::remove_file(&bad).unwrap();
    expect_untouched(&f, &before);
}

#[test]
fn interrupted_restore_leaves_the_original_and_no_temp_files() {
    let f = fixture();
    let before = std::fs::read(&f.live).unwrap();
    let built: RefCell<Option<PathBuf>> = RefCell::new(None);
    let hook = |temp: &Path| -> Result<()> {
        *built.borrow_mut() = Some(temp.to_path_buf());
        let ro = SnippetStore::open_mode(temp, OpenMode::ReadOnly).unwrap();
        assert_eq!(
            ro.all()
                .unwrap()
                .into_iter()
                .map(|s| s.shortcut)
                .collect::<Vec<_>>(),
            [";inv", ";sig"]
        ); // built
        Err(StoreError::Invalid("interrupted".into()))
    };
    assert_eq!(
        SnippetStore::restore_with(&f.backup, &f.live, Some(&hook)).err(),
        Some(StoreError::Invalid("interrupted".into()))
    );
    assert!(built.borrow().as_ref().is_some_and(|p| !p.exists()));
    expect_untouched(&f, &before);
}

#[test]
fn restore_works_after_a_failure_and_the_kept_copy_restores_back() {
    let f = fixture();
    let bad = copy(&f.backup, "bad.sqlite3");
    sql(
        &bad,
        "CREATE TRIGGER t AFTER INSERT ON snippets BEGIN SELECT 1; END",
    );
    assert!(SnippetStore::restore(&bad, &f.live).is_err());
    let kept = SnippetStore::restore(&f.backup, &f.live).unwrap();
    let mut restored = open(&f.live);
    let all = restored.all().unwrap();
    assert_eq!(
        all.iter().map(|s| s.shortcut.as_str()).collect::<Vec<_>>(),
        [";inv", ";sig"]
    );
    assert_eq!(
        all.iter()
            .find(|s| s.shortcut == ";sig")
            .unwrap()
            .folder
            .as_deref(),
        Some("Work")
    );
    restored.close();
    SnippetStore::restore(&kept, &f.live).unwrap(); // undo
    assert_eq!(
        open(&f.live)
            .all()
            .unwrap()
            .into_iter()
            .map(|s| s.content)
            .collect::<Vec<_>>(),
        ["keep me"]
    );
}

#[test]
fn restored_copy_is_built_fresh_and_erases_tombstone_leftovers() {
    let f = fixture();
    let crafted = copy(&f.backup, "crafted.sqlite3");
    let now = "CAST(unixepoch() * 1000 AS INTEGER)";
    sql(
        &crafted,
        &format!(
            "INSERT INTO snippets (id, name, shortcut, content, created_at, modified_at, device_id, deleted)
          VALUES ('{}', 'old', ';gone', 'hidden secret', {now}, {now}, 'd', 1);
        INSERT INTO variables (name, value, modified_at, deleted) VALUES ('old', 'hidden value', {now}, 1);",
            uuid_string(&uuid::Uuid::new_v4())
        ),
    );
    SnippetStore::restore(&crafted, &f.live).unwrap();
    assert!(!file_contains(&f.live, "hidden secret") && !file_contains(&f.live, "hidden value"));
    let store = open(&f.live);
    assert_eq!(store.counts().unwrap().tombstones, 1);
    assert_eq!(
        SnippetStore::schema_objects(store.db().unwrap()).unwrap(),
        SnippetStore::reference_schema(SnippetStore::SCHEMA_VERSION).unwrap()
    );
}

#[test]
fn older_schema_backups_are_migrated_into_the_new_copy() {
    for version in [1usize, 2] {
        let f = fixture();
        let old = f.dir.join(format!("v{version}.sqlite3"));
        let db = raw(&old);
        for m in &crate::migrations::MIGRATIONS[..version] {
            db.execute_batch(m).unwrap();
        }
        db.execute_batch(&format!("PRAGMA user_version = {version}"))
            .unwrap();
        let folder_column = if version == 1 {
            "folder"
        } else {
            "description"
        };
        db.execute_batch(&format!(
            "INSERT INTO snippets (id, name, shortcut, content, {folder_column}, created_at, modified_at, device_id)
          VALUES ('{}', 'a', ';addr', 'Main St', 'Work', 1, 1, 'd')",
            uuid_string(&uuid::Uuid::new_v4())
        ))
        .unwrap();
        drop(db);
        assert_eq!(
            SnippetStore::validate_backup(&old).unwrap().schema,
            version as i64
        );
        SnippetStore::restore(&old, &f.live).unwrap();
        let store = open(&f.live);
        assert_eq!(
            store.current_schema_version().unwrap(),
            SnippetStore::SCHEMA_VERSION
        );
        let all = store.all().unwrap();
        assert_eq!(
            all.iter().map(|s| s.shortcut.as_str()).collect::<Vec<_>>(),
            [";addr"]
        );
        if version == 1 {
            assert_eq!(all[0].folder.as_deref(), Some("Work"));
        }
    }
}

// MARK: default exclusions (A-02)

#[test]
fn default_exclusions_are_seeded_once_and_removals_stick() {
    let url = temp_dir().join("keyloom.sqlite3");
    let ids: std::collections::HashSet<String> = SnippetStore::DEFAULT_EXCLUDED_APPS
        .iter()
        .map(|a| a.0.to_string())
        .collect();
    assert_eq!(
        ids,
        set(&[
            "org.keepassxc.KeePassXC",
            "keepassxc",
            "1Password",
            "Bitwarden",
            "com.bitwarden.desktop",
            "org.gnome.seahorse.Application",
            "org.gnome.World.Secrets"
        ])
    );
    let current = |s: &SnippetStore| {
        s.excluded_apps()
            .unwrap()
            .into_iter()
            .map(|a| a.bundle_id)
            .collect::<std::collections::HashSet<_>>()
    };
    {
        let store = open(&url);
        assert_eq!(current(&store), ids);
        store.set_excluded("1Password", "", false).unwrap();
    }
    let reopened = open(&url);
    assert!(!current(&reopened).contains("1Password")); // not re-added
    reopened
        .set_excluded("org.keepassxc.KeePassXC", "My Vault", true)
        .unwrap();
    reopened.restore_default_exclusions().unwrap();
    let apps = reopened.excluded_apps().unwrap();
    assert_eq!(
        apps.iter()
            .map(|a| a.bundle_id.clone())
            .collect::<std::collections::HashSet<_>>(),
        ids
    );
    assert_eq!(
        apps.iter()
            .find(|a| a.bundle_id == "org.keepassxc.KeePassXC")
            .unwrap()
            .name,
        "My Vault"
    ); // kept
    // Read-only opens never seed.
    let fresh = temp_dir().join("keyloom.sqlite3");
    drop(open(&fresh));
    sql(
        &fresh,
        "DELETE FROM excluded_apps; DELETE FROM meta WHERE key = 'default_exclusions_seeded'",
    );
    assert!(
        SnippetStore::open_mode(&fresh, OpenMode::ReadOnly)
            .unwrap()
            .excluded_apps()
            .unwrap()
            .is_empty()
    );
}

// MARK: K-32 / A-06

#[test]
fn setting_a_sensitive_value_is_one_transaction_and_never_journaled() {
    let store = open(&temp_dir().join("keyloom.sqlite3"));
    store
        .set_variable_with_flags("token", "public", Some(true), None)
        .unwrap();
    let seq = store.latest_local_sequence().unwrap();
    assert!(seq > 0);
    assert_eq!(
        store.variable_entries().unwrap(),
        [VariableEntry::with_flags("token", "public", true, false)]
    );
    store
        .set_variable_with_flags("token", "s3cret", None, Some(true))
        .unwrap(); // the secret must not be journaled
    assert_eq!(store.latest_local_sequence().unwrap(), seq);
    assert_eq!(
        store.variable_entries().unwrap(),
        [VariableEntry::with_flags("token", "s3cret", true, true)]
    );
    assert!(
        store
            .local_changes(0, 500)
            .unwrap()
            .iter()
            .all(|c| c.1.id != "token")
    );
    store
        .set_variable_with_flags("fresh", "x", Some(false), Some(true))
        .unwrap();
    assert!(
        store
            .variable_entries()
            .unwrap()
            .iter()
            .find(|v| v.name == "fresh")
            .unwrap()
            .sensitive
    );
    assert!(
        store
            .set_variable_with_flags("bad name", "x", None, Some(true))
            .is_err()
    );
}
