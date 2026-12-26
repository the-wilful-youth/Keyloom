//! Port of `DataIntegrityStorageTests.swift`: migrations, backup/restore, corruption recovery, counters and the
//! base_hash rule on a single database. Temp directories only.

use super::*;
use crate::store::now;
use keyloom_core::SnippetArchive;
use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, Mutex};

fn fresh_url() -> PathBuf {
    temp_path("keyloom-di", "keyloom.sqlite3")
}

fn kinds(changes: &[(i64, SyncRecord)]) -> Vec<SyncRecordKind> {
    changes.iter().map(|c| c.1.kind).collect()
}

// MARK: 8. migrations

#[test]
fn v1_database_migrates_to_v3_with_full_fidelity_and_seeds_the_log_once() {
    let url = old_database(
        1,
        "INSERT INTO snippets (id, name, shortcut, content, description, folder, trigger, enabled, created_at, modified_at, revision, device_id, deleted) VALUES
          ('11111111-1111-1111-1111-111111111111', 'Sig', ';sig', 'Best,\nAnn — ☕️', 'mail', 'Work', 'immediate', 1, 1000, 2000, 7, 'old', 0),
          ('22222222-2222-2222-2222-222222222222', 'Addr', ';addr', 'Main St 1', NULL, '  work ', 'delimiter', 0, 1100, 2100, 2, 'old', 0),
          ('33333333-3333-3333-3333-333333333333', 'Home', ';home', 'café', NULL, 'Personal', 'immediate', 1, 1200, 2200, 1, 'old', 0),
          ('44444444-4444-4444-4444-444444444444', 'Loose', ';loose', 'x', NULL, NULL, 'immediate', 1, 1300, 2300, 1, 'old', 0),
          ('55555555-5555-5555-5555-555555555555', '', ';gone', '', NULL, 'Old', 'immediate', 1, 1400, 2400, 4, 'old', 1)",
    );
    let mut store = open(&url);
    assert_eq!(store.current_schema_version().unwrap(), 3);
    let all = store.all().unwrap();
    assert_eq!(
        all.iter().map(|s| s.shortcut.as_str()).collect::<Vec<_>>(),
        [";addr", ";home", ";loose", ";sig"]
    );
    let sig = all.last().unwrap();
    assert!(
        sig.content == "Best,\nAnn — ☕️"
            && sig.description.as_deref() == Some("mail")
            && sig.revision == 7
    );
    assert_eq!(sig.folder.as_deref(), Some("Work"));
    assert!(sig.created_at.timestamp() == 1 && sig.modified_at.timestamp() == 2);
    assert!(
        all[0].folder.as_deref() == Some("Work")
            && all[0].trigger == keyloom_core::Trigger::Delimiter
            && !all[0].enabled
    );
    assert!(all[1].folder.as_deref() == Some("Personal") && all[2].folder.is_none());
    assert_eq!(
        store
            .folders()
            .unwrap()
            .into_iter()
            .map(|f| f.name)
            .collect::<Vec<_>>(),
        ["Personal", "Work"]
    );
    assert_eq!(
        store.counts().unwrap(),
        SnippetCounts {
            live: 4,
            enabled: 3,
            tombstones: 1
        }
    );
    let changes = store.local_changes(0, 100).unwrap();
    use SyncRecordKind::{Folder as F, Snippet as S};
    assert_eq!(kinds(&changes), [F, F, S, S, S, S, S]);
    assert!(
        changes
            .iter()
            .any(|c| c.1.deleted && c.1.id == "55555555-5555-5555-5555-555555555555")
    );
    let seq = store.latest_local_sequence().unwrap();
    store.close();
    let reopened = open(&url);
    assert_eq!(reopened.latest_local_sequence().unwrap(), seq);
    assert!(reopened.all().unwrap().len() == 4 && reopened.folders().unwrap().len() == 2);
    assert!(integrity_ok(&url));
}

#[test]
fn v2_database_migrates_to_v3_with_full_fidelity_and_seeds_the_log_once() {
    let url = old_database(
        2,
        "UPDATE meta SET value = 'legacydevice' WHERE key = 'device_id';
        INSERT INTO folders (id, name, created_at, modified_at, revision, device_id, deleted) VALUES
          ('AAAAAAAA-0000-0000-0000-000000000001', 'Work', 10, 20, 3, 'legacydevice', 0),
          ('AAAAAAAA-0000-0000-0000-000000000002', 'Empty', 10, 10, 1, 'legacydevice', 0),
          ('AAAAAAAA-0000-0000-0000-000000000003', '', 10, 30, 2, 'legacydevice', 1);
        INSERT INTO snippets (id, name, shortcut, content, description, folder_id, is_template, trigger, enabled, created_at, modified_at, revision, device_id, deleted) VALUES
          ('11111111-1111-1111-1111-111111111111', 'Inv', ';inv', 'Invoice #{counter:invoice} for {var:client}', NULL,
           'AAAAAAAA-0000-0000-0000-000000000001', 1, 'immediate', 1, 1, 2, 5, 'legacydevice', 0),
          ('22222222-2222-2222-2222-222222222222', 'Plain', ';plain', 'plain {not a template}', 'd', NULL, 0, 'delimiter', 1, 1, 2, 1, 'legacydevice', 0),
          ('33333333-3333-3333-3333-333333333333', '', ';dead', '', NULL, NULL, 0, 'immediate', 1, 1, 9, 3, 'legacydevice', 1);
        INSERT INTO counters VALUES ('invoice', 1041, 5), ('ticket', 7, 5);
        INSERT INTO variables VALUES ('client', 'ACME Ltd', 5), ('token', 's3cr3t', 5)",
    );
    let mut store = open(&url);
    assert!(
        store.current_schema_version().unwrap() == 3 && store.sync_device_id() == "legacydevice"
    );
    let all = store.all().unwrap();
    assert_eq!(all.len(), 2);
    assert!(
        all[0].shortcut == ";inv"
            && all[0].is_template
            && all[0].folder.as_deref() == Some("Work")
            && all[0].revision == 5
    );
    assert!(
        all[1].description.as_deref() == Some("d")
            && all[1].trigger == keyloom_core::Trigger::Delimiter
            && !all[1].is_template
    );
    assert_eq!(
        store
            .folders()
            .unwrap()
            .into_iter()
            .map(|f| f.name)
            .collect::<Vec<_>>(),
        ["Empty", "Work"]
    );
    assert_eq!(
        store
            .counters()
            .unwrap()
            .into_iter()
            .map(|(n, v)| format!("{n}={v}"))
            .collect::<Vec<_>>(),
        ["invoice=1041", "ticket=7"]
    );
    assert_eq!(
        store.variable_entries().unwrap(),
        [
            VariableEntry::new("client", "ACME Ltd"),
            VariableEntry::new("token", "s3cr3t")
        ]
    );
    let changes = store.local_changes(0, 100).unwrap();
    use SyncRecordKind::{Folder as F, Snippet as S};
    assert_eq!(kinds(&changes), [F, F, F, S, S, S]); // variables are local-only
    assert_eq!(changes.iter().filter(|c| c.1.deleted).count(), 2);
    let seq = store.latest_local_sequence().unwrap();
    store.close();
    let reopened = open(&url);
    assert!(
        reopened.latest_local_sequence().unwrap() == seq
            && reopened.current_schema_version().unwrap() == 3
    );
    assert_eq!(reopened.counter_value("invoice").unwrap(), 1041);
    assert!(integrity_ok(&url));
}

// MARK: 9. backup and restore

pub(crate) fn populated_store() -> SnippetStore {
    let store = open(&fresh_url());
    let mut sig = snippet("Sig", ";sig", "Best");
    sig.folder = Some("Work".into());
    store.insert(&sig).unwrap();
    let mut inv = snippet("Inv", ";inv", "#{counter:invoice} {var:client}");
    inv.is_template = true;
    store.insert(&inv).unwrap();
    store.insert(&snippet("Dead", ";dead", "x")).unwrap();
    store
        .delete(&store.find(";dead").unwrap().unwrap().id)
        .unwrap();
    store.create_folder("Empty").unwrap();
    store.set_variable("client", Some("ACME")).unwrap();
    store.set_variable_flags("client", true, false).unwrap();
    store.set_variable("token", Some("s3cr3t")).unwrap();
    store.set_variable_flags("token", false, true).unwrap();
    store.set_counter("invoice", Some(41)).unwrap();
    store
        .set_excluded("com.example.vault", "Vault", true)
        .unwrap();
    store
        .upsert_peer(&SyncPeer::new("peer1", "Mac B", 12, None, false))
        .unwrap();
    let mut r = store.find(";sig").unwrap().unwrap();
    r.content = "Cheers".into();
    r.revision = 9;
    let mut rec = SyncRecord::new(
        SyncRecordKind::Snippet,
        uuid_string(&r.id),
        9,
        now(),
        "peer1",
        false,
        Some(payload::encode_snippet(&r, None)),
    );
    rec.base_revision = Some(3);
    store.apply_remote(&rec).unwrap();
    assert_eq!(store.conflicts().unwrap().len(), 1);
    store
}

fn snapshot(s: &SnippetStore) -> Vec<String> {
    let mut lines: Vec<String> = s
        .all()
        .unwrap()
        .iter()
        .map(|x| {
            format!(
                "{}|{}|{}|{}|{}|{}",
                uuid_string(&x.id),
                x.shortcut,
                x.content,
                x.folder.as_deref().unwrap_or("-"),
                x.revision,
                x.is_template
            )
        })
        .collect();
    lines.extend(
        s.folders()
            .unwrap()
            .iter()
            .map(|f| format!("f|{}|{}", f.name, f.revision)),
    );
    lines.extend(
        s.variable_entries()
            .unwrap()
            .iter()
            .map(|v| format!("v|{}|{}|{}|{}", v.name, v.value, v.synced, v.sensitive)),
    );
    lines.extend(
        s.counters()
            .unwrap()
            .iter()
            .map(|(n, v)| format!("c|{n}|{v}")),
    );
    lines.extend(
        s.excluded_apps()
            .unwrap()
            .iter()
            .map(|a| format!("x|{}", a.bundle_id)),
    );
    lines.extend(
        s.peers()
            .unwrap()
            .iter()
            .map(|p| format!("p|{}|{}", p.device_id, p.last_sequence)),
    );
    lines.extend(
        s.conflicts()
            .unwrap()
            .iter()
            .map(|c| format!("k|{}", c.record_id)),
    );
    lines.push(format!("t|{}", s.counts().unwrap().tombstones));
    lines.push(format!("log|{}", s.latest_local_sequence().unwrap()));
    lines
}

#[test]
fn backup_and_restore_round_trip_every_record_kind() {
    let source = populated_store();
    let expected = snapshot(&source);
    let backup = fresh_url();
    std::fs::create_dir_all(backup.parent().unwrap()).unwrap();
    source.backup(&backup, true, false).unwrap();
    let live = fresh_url();
    open(&live)
        .insert(&snippet("other", ";other", "other library"))
        .unwrap();
    let kept = SnippetStore::restore(&backup, &live).unwrap();
    assert_eq!(
        open(&kept)
            .all()
            .unwrap()
            .into_iter()
            .map(|s| s.shortcut)
            .collect::<Vec<_>>(),
        [";other"]
    ); // kept
    assert_eq!(snapshot(&open(&live)), expected);
    // Default backups drop sensitive variables and nothing else.
    let plain = backup.parent().unwrap().join("plain.sqlite3");
    source.backup(&plain, false, false).unwrap();
    let filtered: Vec<String> = expected
        .into_iter()
        .filter(|l| !l.starts_with("v|token"))
        .collect();
    assert_eq!(snapshot(&open(&plain)), filtered);
}

#[test]
fn restored_database_gets_a_fresh_sync_identity() {
    // Regression (P1): a restored backup kept the device id but rolled its journal back.
    let mut source = populated_store();
    let backup = fresh_url();
    std::fs::create_dir_all(backup.parent().unwrap()).unwrap();
    source.backup(&backup, false, false).unwrap();
    let old_id = source.sync_device_id().to_string();
    let path = source.path().to_path_buf();
    source.close();
    SnippetStore::restore(&backup, &path).unwrap();
    let restored = open(&path);
    assert!(
        restored.sync_device_id() != old_id
            && SnippetStore::is_valid_device_id(restored.sync_device_id())
    );
    assert!(restored.local_changes(0, 100).unwrap().len() >= 4); // everything still queued for re-export
}

#[test]
fn backup_under_concurrent_writers_is_always_consistent() {
    let url = fresh_url();
    drop(open(&url));
    let dir = url.parent().unwrap().join("backups"); // never next to the source
    std::fs::create_dir_all(&dir).unwrap();
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let writer = {
        let (url, stop) = (url.clone(), stop.clone());
        std::thread::spawn(move || -> Result<()> {
            let w = SnippetStore::open(&url)?;
            let mut i = 0;
            // Each transaction adds a pair (snippet + folder), so a consistent copy always has equal counts.
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                let mut s = snippet("n", &format!(";w{i}z"), "c");
                s.folder = Some(format!("F{i}"));
                w.import_snippets(&[s], &[], false)?;
                i += 1;
            }
            Ok(())
        })
    };
    let reader = SnippetStore::open_with(
        &url,
        StoreOptions {
            check_integrity: false,
            ..Default::default()
        },
    )
    .unwrap();
    for n in 0..15 {
        let copy = dir.join(format!("b{n}.sqlite3"));
        reader.backup(&copy, false, false).unwrap();
        let info = SnippetStore::validate_backup(&copy).unwrap();
        assert_eq!(info.snippets, info.folders, "backup {n}: {info:?}");
        assert!(integrity_ok(&copy));
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    writer.join().unwrap().unwrap();
}

#[test]
fn restore_rejects_corrupt_newer_and_truncated_backups_without_touching_live_data() {
    let live = fresh_url();
    open(&live)
        .insert(&snippet("l", ";live", "keep me"))
        .unwrap();
    let dir = live.parent().unwrap();
    let before = std::fs::read(&live).unwrap();
    let good = dir.join("good.sqlite3");
    populated_store().backup(&good, false, false).unwrap();
    let bytes = std::fs::read(&good).unwrap();

    let truncated = dir.join("truncated.sqlite3");
    std::fs::write(&truncated, &bytes[..bytes.len() / 2]).unwrap();
    let mut damaged = bytes.clone();
    damaged[4096 * 2..4096 * 3].fill(0xEE);
    let corrupt = dir.join("corrupt.sqlite3");
    std::fs::write(&corrupt, &damaged).unwrap();
    let newer = dir.join("newer.sqlite3");
    std::fs::write(&newer, &bytes).unwrap();
    sql(&newer, "PRAGMA user_version = 4");

    for bad in [&truncated, &corrupt, &newer] {
        assert!(SnippetStore::restore(bad, &live).is_err(), "{bad:?}");
    }
    assert_eq!(std::fs::read(&live).unwrap(), before);
    let leftovers: Vec<_> = names_in(dir)
        .into_iter()
        .filter(|n| n.contains("before-restore") || n.starts_with('.'))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
    assert_eq!(
        open(&live)
            .all()
            .unwrap()
            .into_iter()
            .map(|s| s.content)
            .collect::<Vec<_>>(),
        ["keep me"]
    );
}

// MARK: D-3: backup targets

/// A backup never lands in its source database's folder: not as a new file, and not over the database or a lock
/// file there, even with replacement confirmed.
#[test]
fn backup_into_the_source_database_folder_is_refused() {
    let url = fresh_url();
    let store = open(&url);
    store.insert(&snippet("a", ";a", "a")).unwrap();
    let dir = url.parent().unwrap().to_path_buf();
    let lock = DatabaseMaintenanceLock::lock_path_for_database(&url);
    std::fs::write(&lock, b"held").unwrap();
    let original = std::fs::read(&url).unwrap();
    // Spelled differently: a `..` detour resolves to the same folder; an upper-case spelling compares equal too.
    let detour = dir.join("sub/../NEW.sqlite3");
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    let upper = PathBuf::from(dir.display().to_string().to_uppercase()).join("agent.lock");
    for (target, replacing) in [
        (dir.join("new.sqlite3"), false),
        (dir.join("new.sqlite3"), true),
        (lock.clone(), true),
        (upper, true),
        (detour, true),
        (url.clone(), true),
    ] {
        assert!(
            store.backup(&target, false, replacing).is_err(),
            "{target:?}"
        );
    }
    assert_eq!(std::fs::read(&lock).unwrap(), b"held");
    assert_eq!(std::fs::read(&url).unwrap(), original);
    assert_eq!(
        names_in(&dir),
        [DatabaseMaintenanceLock::FILE_NAME, "keyloom.sqlite3", "sub"]
    );
}

/// The real data folder is refused too (e.g. the real database while the app runs isolated); support injected.
#[test]
fn backup_target_in_the_real_data_folder_is_refused() {
    let home = fresh_url().parent().unwrap().to_path_buf();
    let support = home.join(".local/share/keyloom");
    std::fs::create_dir_all(&support).unwrap();
    let source = fresh_url();
    std::fs::create_dir_all(source.parent().unwrap()).unwrap();
    let elsewhere = fresh_url();
    std::fs::create_dir_all(elsewhere.parent().unwrap()).unwrap();
    for name in [
        "keyloom.sqlite3",
        "agent.lock",
        DatabaseMaintenanceLock::FILE_NAME,
        "backup.sqlite3",
    ] {
        assert!(
            SnippetStore::backup_target_problem(&support.join(name), &source, &support).is_some()
        );
        let alias = PathBuf::from(support.display().to_string().to_uppercase()).join(name);
        assert!(SnippetStore::backup_target_problem(&alias, &source, &support).is_some());
    }
    // Not yet created: compared by its standardized path.
    let other_support = fresh_url().parent().unwrap().join(".local/share/keyloom");
    assert!(
        SnippetStore::backup_target_problem(
            &other_support.join("b.sqlite3"),
            &source,
            &other_support
        )
        .is_some()
    );
    assert!(SnippetStore::backup_target_problem(&elsewhere, &source, &support).is_none());
    assert!(
        SnippetStore::backup_target_problem(&support.join("sub/b.sqlite3"), &source, &support)
            .is_none()
    );
}

#[test]
fn backup_to_an_unrelated_folder_still_works_with_and_without_replacement() {
    let store = open(&fresh_url());
    store.insert(&snippet("a", ";a", "a")).unwrap();
    let target = fresh_url();
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    store.backup(&target, false, false).unwrap();
    assert!(store.backup(&target, false, false).is_err());
    store.insert(&snippet("b", ";b", "b")).unwrap();
    store.backup(&target, false, true).unwrap();
    assert_eq!(SnippetStore::validate_backup(&target).unwrap().snippets, 2);
}

// MARK: 10. corruption recovery

#[test]
fn salvage_recovers_snippets_folders_variables_and_counters_from_a_damaged_v3_database() {
    let url = fresh_url();
    let mut store = open(&url);
    store.create_folder("Empty folder").unwrap();
    let many: Vec<_> = (0..300)
        .map(|i| {
            let mut s = snippet(
                "n",
                &format!(";s{i:04}"),
                &format!("row{i:04}{}", "x".repeat(200)),
            );
            s.folder = (i % 2 == 0).then(|| "Even".to_string());
            s
        })
        .collect();
    store.import_snippets(&many, &[], false).unwrap();
    store.set_variable("client", Some("ACME")).unwrap();
    store.set_variable_flags("client", true, false).unwrap();
    store.set_variable("token", Some("s3cr3t")).unwrap();
    store.set_variable_flags("token", false, true).unwrap();
    store.set_counter("invoice", Some(1041)).unwrap();
    store.close();

    // Damage the table leaf page holding row 150's content (not an index page; other tables untouched).
    let mut bytes = std::fs::read(&url).unwrap();
    let page = 4096;
    let hit = bytes.windows(7).position(|w| w == b"row0150").unwrap();
    let start = hit / page * page;
    assert!(start > page); // not the header page
    bytes[start..start + page].fill(0xFF);
    std::fs::write(&url, &bytes).unwrap();
    assert!(SnippetStore::open(&url).is_err());

    let saved = SnippetStore::salvage(&url);
    assert!(saved.len() > 250 && saved.len() < 300, "{}", saved.len());
    assert!(
        saved
            .iter()
            .filter(|s| s.folder.as_deref() == Some("Even"))
            .count()
            > 100
    );
    let extras = SnippetStore::salvage_extras(&url);
    assert!(
        extras.folders.contains(&"Empty folder".to_string())
            && extras.folders.contains(&"Even".to_string())
    );
    assert_eq!(extras.counters.get("invoice"), Some(&1041));
    assert!(
        extras
            .variables
            .contains(&VariableEntry::with_flags("client", "ACME", true, false))
    );
    assert!(
        extras
            .variables
            .contains(&VariableEntry::with_flags("token", "s3cr3t", false, true))
    );

    // What `doctor --repair` does: a fresh database plus everything readable.
    let fresh = open(&fresh_url());
    let report = fresh.adopt_salvage(&saved, &extras).unwrap();
    assert_eq!(report.snippets, saved.len());
    let mut names: Vec<String> = fresh
        .folders()
        .unwrap()
        .into_iter()
        .map(|f| f.name)
        .collect();
    names.sort();
    assert_eq!(names, ["Empty folder", "Even"]);
    assert_eq!(fresh.counter_value("invoice").unwrap(), 1041);
    assert_eq!(fresh.variable_entries().unwrap().len(), 2);
}

// MARK: 11. counters

#[test]
fn counters_are_atomic_across_connections_roll_back_and_never_journal() {
    let url = fresh_url();
    let setup = open(&url);
    let seq_before = setup.latest_local_sequence().unwrap();
    let values = Arc::new(Mutex::new(Vec::new()));
    let handles: Vec<_> = (0..8)
        .map(|_| {
            let (url, values) = (url.clone(), values.clone());
            std::thread::spawn(move || -> Result<()> {
                let s = SnippetStore::open_with(
                    &url,
                    StoreOptions {
                        check_integrity: false,
                        ..Default::default()
                    },
                )?;
                for i in 0..50 {
                    s.begin_transaction()?;
                    let v = s.reserve_counter("invoice")?;
                    if i % 5 == 4 {
                        s.rollback(); // failed expansion: number not consumed
                        continue;
                    }
                    s.commit()?;
                    values.lock().unwrap().push(v);
                }
                Ok(())
            })
        })
        .collect();
    for h in handles {
        h.join().unwrap().unwrap();
    }
    let values = values.lock().unwrap().clone();
    let unique: HashSet<i64> = values.iter().copied().collect();
    assert!(values.len() == 8 * 40 && unique.len() == values.len()); // never repeats
    assert_eq!(unique, (1..=8 * 40).collect::<HashSet<_>>()); // rollbacks leave no holes
    assert_eq!(setup.counter_value("invoice").unwrap(), 8 * 40);
    assert_eq!(setup.latest_local_sequence().unwrap(), seq_before); // never journaled for sync

    // Import only ever moves a counter up.
    let with = |pairs: &[(&str, i64)]| {
        let mut a = SnippetArchive::new(vec![]);
        a.counters = Some(
            pairs
                .iter()
                .map(|(k, v)| (k.to_string(), *v))
                .collect::<BTreeMap<_, _>>(),
        );
        a
    };
    setup
        .import_archive(&with(&[("invoice", 5), ("ticket", 9)]), false, true, false)
        .unwrap();
    assert!(
        setup.counter_value("invoice").unwrap() == 320
            && setup.counter_value("ticket").unwrap() == 9
    );
    setup
        .import_archive(&with(&[("invoice", 999)]), false, true, false)
        .unwrap();
    assert_eq!(setup.counter_value("invoice").unwrap(), 999);
    setup
        .import_archive(&with(&[("invoice", 1)]), false, false, false)
        .unwrap();
    assert_eq!(setup.counter_value("invoice").unwrap(), 999);
}

// MARK: base_hash rule (P0 regression, unit level)

#[test]
fn colliding_base_revision_with_another_base_hash_is_a_conflict() {
    let store = open(&fresh_url());
    let s = snippet("n", ";c", "base");
    let record = |content: &str, rev: i64, base: Option<i64>, hash: Option<String>| {
        let mut x = s.clone();
        x.content = content.into();
        x.revision = rev;
        let mut r = SyncRecord::new(
            SyncRecordKind::Snippet,
            uuid_string(&s.id),
            rev,
            now(),
            "peer",
            false,
            Some(payload::encode_snippet(&x, None)),
        );
        r.base_revision = base;
        r.base_hash = hash;
        r
    };
    assert_eq!(
        store
            .apply_remote(&record("ours at 3", 3, None, None))
            .unwrap(),
        SyncApplyResult::Applied
    ); // L = S = 3
    // A different lineage's revision 3 as base: conflict, not overwrite.
    let other_hash =
        SnippetStore::content_hash(&record("someone else's 3", 3, None, None)).unwrap();
    assert!(is_conflict(
        &store
            .apply_remote(&record(
                "built on theirs",
                4,
                Some(3),
                Some(other_hash.clone())
            ))
            .unwrap()
    ));
    assert_eq!(store.find(";c").unwrap().unwrap().content, "ours at 3");
    let ours_hash = SnippetStore::content_hash(&record("ours at 3", 3, None, None)).unwrap();
    let both = format!("{other_hash},{ours_hash}");
    assert_eq!(
        store
            .apply_remote(&record("built on ours", 4, Some(3), Some(both)))
            .unwrap(),
        SyncApplyResult::Applied
    );
    // Unpushed local edits (L != S) are never replaced by a colliding base either.
    let mut live = store.find(";c").unwrap().unwrap();
    live.content = "unpushed".into();
    store.update(&live).unwrap(); // L = 5, S = 4
    assert!(is_conflict(
        &store
            .apply_remote(&record("their 6", 6, Some(5), Some(other_hash)))
            .unwrap()
    ));
    assert_eq!(store.find(";c").unwrap().unwrap().content, "unpushed");
}

/// Journal rows of variables no longer syncable must not use up the batch limit.
#[test]
fn local_changes_skips_unsyncable_variables_without_using_the_limit() {
    let store = open(&fresh_url());
    for i in 0..3 {
        store
            .set_variable_with_flags(&format!("v{i}"), "x", Some(true), Some(false))
            .unwrap();
        store
            .set_variable_flags(&format!("v{i}"), false, false)
            .unwrap();
    }
    store.insert(&snippet("t", ";t", "body")).unwrap();
    let changes = store.local_changes(0, 1).unwrap();
    assert_eq!(kinds(&changes), [SyncRecordKind::Snippet]);
    assert!(
        store
            .local_changes(changes.last().unwrap().0, 1)
            .unwrap()
            .is_empty()
    );
}
