//! Ports of SyncEngineTests.swift and SyncBaseRevisionTests.swift, plus the engine-driven tests of
//! FolderTransportHostileFileTests.swift (`hostilePeerFileBecomesAnIssueAndSyncCarriesOn`) and SyncPasswordTests.swift
//! (`runsKeepTheKeyFileInStepAndAskOnceAfterAPasswordChange`). Fake databases, a temp folder, in-memory keys.

use std::sync::Arc;

use chrono::Utc;

use super::support::*;
use crate::*;

fn issue(id: &str, error: SyncError) -> SyncIssue {
    SyncIssue::new(Some(id), error)
}

fn manifest_path(folder: &std::path::Path, id: &str) -> std::path::PathBuf {
    device_dir(folder, id).join("manifest.klsm")
}

#[test]
fn create_edit_delete_propagates() {
    let folder = make_temp_folder();
    let d = pair(&["A", "B"], folder.path());
    let (a, b) = (&d[0], &d[1]);
    a.db.edit_kind("x", "one", SyncRecordKind::Snippet);
    a.db.edit_kind("f", "folder", SyncRecordKind::Folder);
    a.db.edit_kind("v", "value", SyncRecordKind::Variable);
    let pushed = a.sync();
    assert!(pushed.pushed_bundles == 1 && pushed.pushed_records == 3 && pushed.issues.is_empty());
    let pulled = b.sync();
    assert!(pulled.applied == 3 && pulled.issues.is_empty());
    assert_eq!(b.db.text("x").as_deref(), Some("one"));
    assert_eq!(
        b.db.text_kind("f", SyncRecordKind::Folder).as_deref(),
        Some("folder")
    );
    assert_eq!(
        b.db.text_kind("v", SyncRecordKind::Variable).as_deref(),
        Some("value")
    );
    assert_eq!(b.peer("A").unwrap().name, "Mac A");
    assert_eq!(b.peer("A").unwrap().last_sequence, 3);

    a.db.edit("x", "two");
    sync_all(&[a, b], 1);
    assert_eq!(b.db.text("x").as_deref(), Some("two"));

    b.db.delete("x");
    sync_all(&[b, a], 1);
    assert_eq!(a.db.text("x"), None);
    assert!(a.db.record("snippet/x").unwrap().deleted);
    let status = a.engine.status();
    assert!(status.last_success.is_some() && status.last_error.is_none());
}

#[test]
fn concurrent_edits_are_preserved_as_conflicts() {
    let folder = make_temp_folder();
    let d = pair(&["A", "B"], folder.path());
    let (a, b) = (&d[0], &d[1]);
    a.db.edit("x", "base");
    sync_all(&[a, b], 1);
    a.db.edit("x", "from A");
    b.db.edit("x", "from B");
    a.sync();
    let result = b.sync();
    assert_eq!(result.conflicts.len(), 1);
    assert_eq!(b.db.text("x").as_deref(), Some("from B")); // local kept
    let conflict = b.db.conflicts().unwrap().remove(0);
    assert_eq!(conflict.remote.payload.as_deref(), Some(&b"from A"[..]));
    assert_eq!(b.engine.status().pending_conflicts, 1);
    a.sync();
    assert_eq!(a.db.conflicts().unwrap().len(), 1); // A keeps its own and preserves B's
}

#[test]
fn reruns_and_redelivery_are_idempotent() {
    let folder = make_temp_folder();
    let d = pair(&["A", "B"], folder.path());
    let (a, b) = (&d[0], &d[1]);
    a.db.edit("x", "one");
    a.db.edit("y", "two");
    sync_all(&[a, b], 1);
    let manifest = std::fs::read(manifest_path(folder.path(), "A")).unwrap();

    let again = sync_all(&[a, b], 1);
    assert!(
        again
            .iter()
            .all(|r| r.pushed_bundles == 0 && r.applied == 0 && r.issues.is_empty())
    );
    assert_eq!(
        std::fs::read(manifest_path(folder.path(), "A")).unwrap(),
        manifest
    ); // no rewrite

    // Interrupted run before the peer state was saved: the bundle is applied again, harmlessly.
    let mut peer = b.peer("A").unwrap();
    peer.last_sequence = 0;
    b.db.upsert_peer(&peer).unwrap();
    let redelivered = b.sync();
    assert!(
        redelivered.unchanged == 2 && redelivered.applied == 0 && redelivered.conflicts.is_empty()
    );
    assert_eq!(b.peer("A").unwrap().last_sequence, 2);
}

#[test]
fn partial_temp_and_foreign_files_are_ignored() {
    let folder = make_temp_folder();
    let d = pair(&["A", "B"], folder.path());
    let (a, b) = (&d[0], &d[1]);
    a.db.edit("x", "one");
    a.sync();
    let bundles = device_dir(folder.path(), "A").join("bundles");
    for junk in [
        ".9.klsb.1234.tmp",
        "9 2.klsb",
        "009.klsb",
        "1 (conflicted copy).klsb",
        "notes.txt",
        ".DS_Store",
    ] {
        std::fs::write(bundles.join(junk), "garbage").unwrap();
    }
    std::fs::create_dir_all(folder.path().join("keyloom-sync/v1/devices/.hidden")).unwrap();
    let result = b.sync();
    assert!(result.issues.is_empty() && result.applied == 1);
    assert_eq!(a.transport.bundle_sequences("A").unwrap(), [1]);
}

#[test]
fn manifest_tampering_and_rollback_are_detected() {
    let folder = make_temp_folder();
    let d = pair(&["A", "B"], folder.path());
    let (a, b) = (&d[0], &d[1]);
    let manifest = manifest_path(folder.path(), "A");
    a.db.edit("x", "one");
    sync_all(&[a, b], 1);
    let old = std::fs::read(&manifest).unwrap();
    a.db.edit("x", "two");
    sync_all(&[a, b], 1);
    let current = std::fs::read(&manifest).unwrap();

    std::fs::write(&manifest, flip_byte(&current, current.len() - 5)).unwrap();
    let result = b.sync();
    assert_eq!(result.issues, [issue("A", SyncError::AuthenticationFailed)]);

    std::fs::write(&manifest, &old).unwrap(); // authentic but stale
    let rollback = SyncError::ManifestRollback {
        device_id: "A".into(),
        manifest: 1,
        last_applied: 2,
    };
    let result = b.sync();
    assert_eq!(result.issues, [issue("A", rollback.clone())]);
    assert_eq!(b.peer("A").unwrap().last_sequence, 2);
    assert_eq!(b.engine.status().last_error, Some(rollback));
}

#[test]
fn replayed_and_misplaced_bundles_are_rejected() {
    let folder = make_temp_folder();
    let d = pair(&["A", "B", "C"], folder.path());
    let (a, b, c) = (&d[0], &d[1], &d[2]);
    a.db.edit("x", "one");
    a.sync();
    a.db.edit("x", "two");
    sync_all(&[a, b, c], 1);
    assert_eq!(b.peer("A").unwrap().last_sequence, 2);

    // Old bundle 1 renamed to look new.
    let a_bundles = device_dir(folder.path(), "A").join("bundles");
    std::fs::copy(a_bundles.join("1.klsb"), a_bundles.join("5.klsb")).unwrap();
    let result = b.sync();
    assert_eq!(
        result.issues,
        [issue(
            "A",
            SyncError::SequenceMismatch {
                expected: 5,
                found: 1
            }
        )]
    );
    assert!(b.db.text("x").as_deref() == Some("two") && b.peer("A").unwrap().last_sequence == 2);
    std::fs::remove_file(a_bundles.join("5.klsb")).unwrap();

    // A's bundle planted in C's folder.
    let c_bundles = device_dir(folder.path(), "C").join("bundles");
    std::fs::create_dir_all(&c_bundles).unwrap();
    std::fs::copy(a_bundles.join("2.klsb"), c_bundles.join("2.klsb")).unwrap();
    let result = b.sync();
    assert_eq!(
        result.issues,
        [issue(
            "C",
            SyncError::DeviceMismatch {
                expected: "C".into(),
                found: "A".into()
            }
        )]
    );
}

#[test]
fn missing_bundle_stops_at_gap_until_it_arrives() {
    let folder = make_temp_folder();
    let d = pair(&["A", "B"], folder.path());
    let (a, b) = (&d[0], &d[1]);
    for i in 1..=3 {
        a.db.edit(&format!("s{i}"), &format!("v{i}"));
        a.sync();
    }
    let bundles = device_dir(folder.path(), "A").join("bundles");
    let aside = folder.path().join("aside.klsb");
    std::fs::rename(bundles.join("2.klsb"), &aside).unwrap();
    let result = b.sync();
    assert_eq!(
        result.issues,
        [issue(
            "A",
            SyncError::Gap {
                device_id: "A".into(),
                last_applied: 1,
                bundle_previous: 2
            }
        )]
    );
    assert!(b.db.text("s1").as_deref() == Some("v1") && b.db.text("s3").is_none());
    std::fs::rename(&aside, bundles.join("2.klsb")).unwrap();
    let result = b.sync();
    assert!(result.issues.is_empty() && b.db.text("s3").as_deref() == Some("v3"));
}

#[test]
fn three_devices_converge() {
    let folder = make_temp_folder();
    let d = pair(&["A", "B", "C"], folder.path());
    let (a, b, c) = (&d[0], &d[1], &d[2]);
    a.db.edit("a", "from A");
    b.db.edit("b", "from B");
    c.db.edit("c", "from C");
    sync_all(&[a, b, c], 2);
    for dev in &d {
        assert_eq!(dev.db.text("a").as_deref(), Some("from A"));
        assert_eq!(dev.db.text("b").as_deref(), Some("from B"));
        assert_eq!(dev.db.text("c").as_deref(), Some("from C"));
    }
    c.db.delete("a");
    b.db.edit("b", "B edited");
    sync_all(&[c, b, a], 2);
    for dev in &d {
        assert!(dev.db.text("a").is_none() && dev.db.text("b").as_deref() == Some("B edited"));
        assert!(dev.db.conflicts().unwrap().is_empty());
    }
}

#[test]
fn work_per_run_is_bounded() {
    let limits = SyncLimits {
        max_records_per_bundle: 2,
        max_bundles_pushed_per_run: 2,
        max_bundles_pulled_per_run: 2,
        ..SyncLimits::default()
    };
    let folder = make_temp_folder();
    let d = pair_with_limits(&["A", "B"], folder.path(), limits);
    let (a, b) = (&d[0], &d[1]);
    for i in 1..=5 {
        a.db.edit(&format!("s{i}"), &format!("v{i}"));
    }
    let r = a.sync();
    assert!(r.pushed_bundles == 2 && r.pushed_records == 4 && r.has_more);
    let r = a.sync();
    assert!(r.pushed_bundles == 1 && !r.has_more);
    let r = b.sync();
    assert!(r.applied == 4 && r.has_more);
    let r = b.sync();
    assert!(r.applied == 1 && !r.has_more);
    assert_eq!(b.db.text("s5").as_deref(), Some("v5"));
}

#[test]
fn oversized_batches_are_split_until_they_fit() {
    // Linux addition: SyncError::Oversize from encoding halves the batch instead of failing the run.
    let limits = SyncLimits {
        max_plaintext_bytes: 600,
        ..SyncLimits::default()
    };
    let folder = make_temp_folder();
    let d = pair_with_limits(&["A", "B"], folder.path(), limits);
    let (a, b) = (&d[0], &d[1]);
    for i in 1..=4 {
        a.db.edit(&format!("s{i}"), &"x".repeat(100));
    }
    let r = a.sync();
    assert!(r.issues.is_empty() && r.pushed_records == 4 && r.pushed_bundles > 1);
    assert_eq!(b.sync().applied, 4);
}

#[test]
fn wiped_folder_is_repopulated() {
    let folder = make_temp_folder();
    let d = pair(&["A", "B"], folder.path());
    let (a, b) = (&d[0], &d[1]);
    a.db.edit("x", "one");
    a.db.edit("y", "two");
    sync_all(&[a, b], 1);
    std::fs::remove_dir_all(device_dir(folder.path(), "A")).unwrap();
    let r = a.sync();
    assert!(r.pushed_records == 2 && r.issues.is_empty());
    let c = Device::new("C", folder.path(), a.keyring());
    c.sync();
    assert!(c.db.text("x").as_deref() == Some("one") && c.db.text("y").as_deref() == Some("two"));
    assert!(b.sync().issues.is_empty()); // B already had it all
}

#[test]
fn key_rotation_keeps_old_bundles_readable_and_locks_out_removed_device() {
    let folder = make_temp_folder();
    let d = pair(&["A", "B", "C"], folder.path());
    let (a, b, c) = (&d[0], &d[1], &d[2]);
    a.db.edit("x", "old key");
    sync_all(&[a, b, c], 1);

    let code = a.engine.remove_device("C").unwrap();
    assert!(a.peer("C").unwrap().removed);
    a.db.edit("y", "new key");
    a.sync();

    // B hasn't entered the new code yet: it can read nothing new from A.
    let r = b.sync();
    assert!(r.issues.contains(&issue("A", SyncError::UnknownKey(2))));
    b.keys.save(&b.keyring().adopting(&code).unwrap()).unwrap();
    let r = b.sync();
    assert!(r.issues.is_empty() && b.db.text("y").as_deref() == Some("new key"));

    // A device paired after the rotation reads epoch-1 bundles via the retired keys in a current-key manifest.
    let e = Device::new(
        "E",
        folder.path(),
        SyncKeyring::from_recovery_code(&code).unwrap(),
    );
    let r = e.sync();
    assert!(r.issues.is_empty());
    assert!(
        e.db.text("x").as_deref() == Some("old key")
            && e.db.text("y").as_deref() == Some("new key")
    );
    assert_eq!(e.keyring().key_ids(), [1, 2]);

    // The removed device keeps writing with the old key: A ignores its folder; C can't read new data.
    c.db.edit("z", "from removed");
    let r = c.sync();
    assert!(r.issues.contains(&issue("A", SyncError::UnknownKey(2))));
    assert!(c.db.text("y").is_none());
    let r = a.sync();
    assert!(r.issues.is_empty() && a.db.text("z").is_none());
}

/// A removed device still holds the old key. Once a peer is known to use the new epoch, an old-epoch bundle planted
/// in its folder (huge sequence, previous 0) is rejected: no forged record, and the peer's real later edits still
/// apply.
#[test]
fn removed_device_cannot_forge_old_epoch_bundles_for_a_peer_on_the_new_key() {
    let folder = make_temp_folder();
    let d = pair(&["A", "B", "C"], folder.path());
    let (a, b, c) = (&d[0], &d[1], &d[2]);
    b.db.edit("x", "from B");
    sync_all(&[b, a, c], 1);

    let code = a.engine.remove_device("C").unwrap();
    b.keys.save(&b.keyring().adopting(&code).unwrap()).unwrap();
    sync_all(&[b, a], 1); // B writes a new-epoch manifest; A, caught up, learns B uses epoch 2
    assert_eq!(a.peer("B").unwrap().key_epoch, 2);
    let applied = a.peer("B").unwrap().last_sequence;

    let forged = SyncRecord::new(
        SyncRecordKind::Snippet,
        "evil",
        1,
        Utc::now(),
        "B",
        false,
        Some(b"forged".to_vec()),
    );
    let sealed = SyncBundle::encode(
        &[forged],
        "B",
        999_999_999,
        0,
        Utc::now(),
        &c.keyring(),
        &SyncLimits::default(),
    )
    .unwrap();
    c.transport.write_bundle(&sealed, "B", 999_999_999).unwrap();
    let r = a.sync();
    assert!(r.issues.contains(&issue(
        "B",
        SyncError::RetiredKey {
            device_id: "B".into(),
            key_id: 1,
            peer_epoch: 2
        }
    )));
    assert!(a.db.text("evil").is_none() && a.peer("B").unwrap().last_sequence == applied);

    b.db.edit("y", "real edit");
    b.sync();
    a.engine.sync_once().unwrap();
    assert!(a.db.text("y").as_deref() == Some("real edit") && a.db.text("evil").is_none());
}

#[test]
fn sync_without_keys_fails() {
    let folder = make_temp_folder();
    let engine = SyncEngine::new(
        FakeDatabase::new("A"),
        Arc::new(FolderTransport::new(folder.path())),
        Arc::new(InMemoryKeyStore::new(None)),
        "Mac",
        SyncLimits::default(),
    );
    assert_eq!(engine.sync_once().unwrap_err(), SyncError::NoKeys);
    assert_eq!(engine.status().last_error, Some(SyncError::NoKeys));
    let other = make_temp_folder();
    let bad = SyncEngine::new(
        FakeDatabase::new("../x"),
        Arc::new(FolderTransport::new(other.path())),
        Arc::new(InMemoryKeyStore::new(Some(SyncKeyring::generate()))),
        "Mac",
        SyncLimits::default(),
    );
    assert_eq!(
        bad.sync_once().unwrap_err(),
        SyncError::InvalidDeviceId("../x".into())
    );
}

#[test]
fn device_names_are_capped_at_128_characters() {
    let folder = make_temp_folder();
    let engine = SyncEngine::new(
        FakeDatabase::new("A"),
        Arc::new(FolderTransport::new(folder.path())),
        Arc::new(InMemoryKeyStore::new(None)),
        &"é".repeat(200),
        SyncLimits::default(),
    );
    assert_eq!(engine.device_name(), "é".repeat(128));
}

#[cfg(target_os = "linux")]
#[test]
fn folder_watcher_fires_on_peer_engine_runs() {
    use std::sync::mpsc;
    use std::time::Duration;

    let folder = make_temp_folder();
    let d = pair(&["A", "B"], folder.path());
    let (a, b) = (&d[0], &d[1]);
    let (tx, rx) = mpsc::channel();
    let tx = std::sync::Mutex::new(tx);
    a.transport
        .start_watching(Box::new(move || {
            let _ = tx.lock().unwrap().send(());
        }))
        .unwrap();
    let drain = |gap: u64| while rx.recv_timeout(Duration::from_millis(gap)).is_ok() {};

    b.db.edit("x", "one");
    b.sync(); // creates B's folder, bundle and manifest
    assert!(rx.recv_timeout(Duration::from_secs(5)).is_ok());
    drain(500);

    b.db.edit("x", "two");
    b.sync(); // writes into B/bundles, watched after the re-arm
    assert!(rx.recv_timeout(Duration::from_secs(5)).is_ok());
    a.transport.stop_watching();
    drain(300);
    b.db.edit("x", "three");
    b.sync();
    assert!(rx.recv_timeout(Duration::from_secs(1)).is_err());
}

// MARK: SyncBaseRevisionTests.swift

fn bundle_records(device: &Device, id: &str) -> Vec<SyncRecord> {
    let seq = *device
        .transport
        .bundle_sequences(id)
        .unwrap()
        .iter()
        .max()
        .unwrap();
    let data = device.transport.read_bundle(id, seq).unwrap().unwrap();
    SyncBundle::decode(&data, &device.keyring(), &SyncLimits::default())
        .unwrap()
        .1
}

#[test]
fn more_edits_elsewhere_no_longer_win_silently() {
    let folder = make_temp_folder();
    let d = pair(&["A", "B"], folder.path());
    let (a, b) = (&d[0], &d[1]);
    a.db.edit("x", "base");
    sync_all(&[a, b], 1);
    a.db.edit("x", "A once"); // rev 2, base 1
    for i in 1..=3 {
        b.db.edit("x", &format!("B edit {i}")); // rev 4, base 1
    }
    a.sync();
    let rb = b.sync();
    let ra = a.sync();
    assert!(rb.conflicts.len() == 1 && ra.conflicts.len() == 1);
    // Each side keeps its own…
    assert!(
        a.db.text("x").as_deref() == Some("A once")
            && b.db.text("x").as_deref() == Some("B edit 3")
    );
    // …and holds the other's.
    assert_eq!(
        a.db.conflicts().unwrap()[0].remote.payload.as_deref(),
        Some(&b"B edit 3"[..])
    );
    assert_eq!(
        b.db.conflicts().unwrap()[0].remote.payload.as_deref(),
        Some(&b"A once"[..])
    );
    assert!(a.sync().conflicts.is_empty() && b.sync().conflicts.is_empty()); // no duplicates
}

#[test]
fn sequential_edits_still_apply_cleanly() {
    let folder = make_temp_folder();
    let d = pair(&["A", "B"], folder.path());
    let (a, b) = (&d[0], &d[1]);
    a.db.edit("x", "one");
    sync_all(&[a, b], 1);
    for i in 1..=3 {
        b.db.edit("x", &format!("B {i}"));
    }
    sync_all(&[b, a], 1);
    assert_eq!(a.db.text("x").as_deref(), Some("B 3"));
    a.db.edit("x", "A again");
    a.db.delete("x");
    sync_all(&[a, b], 1);
    assert!(b.db.text("x").is_none() && b.db.record("snippet/x").unwrap().deleted);
    assert!(a.db.conflicts().unwrap().is_empty() && b.db.conflicts().unwrap().is_empty());
}

#[test]
fn base_revision_travels_inside_bundles() {
    let folder = make_temp_folder();
    let d = pair(&["A", "B"], folder.path());
    let (a, b) = (&d[0], &d[1]);
    a.db.edit("x", "one");
    a.sync();
    let sent: Vec<_> = bundle_records(a, "A")
        .iter()
        .map(|r| r.base_revision)
        .collect();
    assert_eq!(sent, [None]); // never synced yet
    b.sync();
    b.db.edit("x", "two");
    b.sync();
    let sent = bundle_records(b, "B");
    assert!(sent.iter().map(|r| r.base_revision).eq([Some(1)]));
    assert!(sent.iter().map(|r| r.revision).eq([2]));
    let applied = a.sync();
    assert!(applied.applied == 1 && a.db.record("snippet/x").unwrap().base_revision == Some(1));
}

#[test]
fn descendant_arriving_before_ancestor_fast_forwards() {
    let folder = make_temp_folder();
    let d = pair(&["A", "B", "C"], folder.path());
    let (a, b, c) = (&d[0], &d[1], &d[2]);
    a.db.edit("x", "v1");
    sync_all(&[a, b, c], 1);
    a.db.edit("x", "v2 by A");
    sync_all(&[a, b], 1);
    b.db.edit("x", "v3 by B"); // rev 3, base 2
    b.sync();
    // The provider hasn't delivered A's bundle 2 to C yet.
    let a_bundle = device_dir(folder.path(), "A").join("bundles/2.klsb");
    let aside = folder.path().join("held.klsb");
    std::fs::rename(&a_bundle, &aside).unwrap();
    c.sync();
    assert_eq!(c.db.text("x").as_deref(), Some("v3 by B"));
    std::fs::rename(&aside, &a_bundle).unwrap();
    let late = c.sync();
    assert!(
        late.ignored == 1
            && late.conflicts.is_empty()
            && c.db.text("x").as_deref() == Some("v3 by B")
    );
}

// MARK: FolderTransportHostileFileTests.swift (engine part)

#[test]
fn hostile_peer_file_becomes_an_issue_and_sync_carries_on() {
    let folder = make_temp_folder();
    let code = SyncKeyring::generate().recovery_code();
    let a = Device::new(
        "A",
        folder.path(),
        SyncKeyring::from_recovery_code(&code).unwrap(),
    );
    let c = Device::new(
        "C",
        folder.path(),
        SyncKeyring::from_recovery_code(&code).unwrap(),
    );
    std::fs::create_dir_all(device_dir(folder.path(), "B").join("bundles")).unwrap();
    // A FIFO where B's manifest should be: never blocks, becomes an issue for B only.
    let fifo = manifest_path(folder.path(), "B");
    rustix::fs::mknodat(
        rustix::fs::CWD,
        &fifo,
        rustix::fs::FileType::Fifo,
        rustix::fs::Mode::from_raw_mode(0o600),
        0,
    )
    .unwrap();
    c.db.edit("x", "from C");
    c.sync();
    let result = a.sync();
    assert!(
        result
            .issues
            .iter()
            .any(|i| i.device_id.as_deref() == Some("B"))
    );
    assert_eq!(a.db.text("x").as_deref(), Some("from C"));
}

// MARK: SyncPasswordTests.swift (engine part)

const PASSWORD: &str = "correct horse battery";
const FAST: u32 = 100_000;

#[test]
fn runs_keep_the_key_file_in_step_and_ask_once_after_a_password_change() {
    let folder = make_temp_folder();
    let storage = FolderTransport::new(folder.path());
    let (group, _) = SyncPassword::connect(&storage, None, PASSWORD, FAST).unwrap();
    let a = Device::new("a", folder.path(), group.clone());
    let (joined, _) = SyncPassword::connect(&storage, None, PASSWORD, FAST).unwrap();
    let b = Device::new("b", folder.path(), joined);
    a.db.edit("s1", "one");
    a.sync();
    b.sync();
    assert_eq!(b.db.text("s1").as_deref(), Some("one"));

    // A replaced key reaches the other device through the file: no password needed.
    a.engine.rotate_key().unwrap();
    a.db.edit("s1", "two");
    a.sync();
    b.sync();
    assert_eq!(b.db.text("s1").as_deref(), Some("two"));
    assert_eq!(b.keyring().key_ids(), [1, 2]);

    // A deleted key file is restored by the next run.
    std::fs::remove_file(folder.path().join("keyloom-sync/v1/sync-key")).unwrap();
    b.sync();
    assert!(storage.read_key_file().unwrap().is_some());

    // New password: the key changes too; the other device is asked once, then catches up.
    let changed =
        SyncPassword::change(&storage, &a.keyring(), "a brand new password", FAST).unwrap();
    a.keys.save(&changed).unwrap();
    a.db.edit("s1", "three");
    a.sync();
    assert_eq!(
        b.engine.sync_once().unwrap_err(),
        SyncError::PasswordRequired
    );
    assert_eq!(
        SyncPassword::unlock(&storage, Some(&b.keyring()), PASSWORD).unwrap_err(),
        SyncError::WrongPassword
    );
    b.keys
        .save(&SyncPassword::unlock(&storage, Some(&b.keyring()), "a brand new password").unwrap())
        .unwrap();
    b.sync();
    assert_eq!(b.db.text("s1").as_deref(), Some("three"));

    // A device from before passwords is asked for it once the group has one.
    let legacy = Device::new(
        "c",
        folder.path(),
        SyncKeyring::from_recovery_code(&group.recovery_code()).unwrap(),
    );
    assert_eq!(
        legacy.engine.sync_once().unwrap_err(),
        SyncError::PasswordRequired
    );
}
