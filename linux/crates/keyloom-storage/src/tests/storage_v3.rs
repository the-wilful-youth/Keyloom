//! Port of `StorageV3Tests.swift`.

use super::*;
use crate::rules;
use crate::store::now;
use keyloom_core::{SnippetArchive, Trigger};
use std::collections::{BTreeMap, HashSet};

fn log_count(store: &SnippetStore) -> i64 {
    store.latest_local_sequence().unwrap()
}

/// A remote snippet record as another device would send it. `base` None = the previous revision (an ordinary edit by
/// a peer that had synced the version before); Some(x) sets it explicitly.
fn remote_snippet(
    s: &Snippet,
    revision: i64,
    deleted: bool,
    device: &str,
    base: Option<Option<i64>>,
) -> SyncRecord {
    let mut s = s.clone();
    s.revision = revision;
    let payload = (!deleted).then(|| payload::encode_snippet(&s, s.folder_id.as_ref()));
    let mut r = SyncRecord::new(
        SyncRecordKind::Snippet,
        uuid_string(&s.id),
        revision,
        now(),
        device,
        deleted,
        payload,
    );
    r.base_revision = base.unwrap_or(if revision > 1 {
        Some(revision - 1)
    } else {
        None
    });
    r
}

fn remote(s: &Snippet, revision: i64) -> SyncRecord {
    remote_snippet(s, revision, false, "peer", None)
}

fn remote_deleted(s: &Snippet, revision: i64) -> SyncRecord {
    remote_snippet(s, revision, true, "peer", None)
}

fn kinds(changes: &[(i64, SyncRecord)]) -> Vec<SyncRecordKind> {
    changes.iter().map(|c| c.1.kind).collect()
}

fn content_of(store: &SnippetStore, shortcut: &str) -> Option<String> {
    store.find(shortcut).unwrap().map(|s| s.content)
}

// MARK: migration

#[test]
fn migration_from_v2_keeps_all_data_and_seeds_the_sync_log() {
    let url = temp_db();
    std::fs::create_dir_all(url.parent().unwrap()).unwrap();
    sql(
        &url,
        "CREATE TABLE snippets (id TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL, shortcut TEXT NOT NULL, content TEXT NOT NULL,
          description TEXT, folder TEXT, trigger TEXT NOT NULL DEFAULT 'immediate' CHECK (trigger IN ('immediate','delimiter')),
          enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0,1)), created_at INTEGER NOT NULL, modified_at INTEGER NOT NULL,
          revision INTEGER NOT NULL DEFAULT 1, device_id TEXT NOT NULL, deleted INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0,1)),
          folder_id TEXT, is_template INTEGER NOT NULL DEFAULT 0 CHECK (is_template IN (0,1))) STRICT;
        CREATE UNIQUE INDEX snippets_live_shortcut ON snippets(shortcut) WHERE deleted = 0;
        CREATE INDEX snippets_live_folder_id ON snippets(folder_id) WHERE deleted = 0;
        CREATE TABLE meta (key TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL) STRICT;
        INSERT INTO meta VALUES ('device_id', 'dev');
        CREATE TABLE folders (id TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL, created_at INTEGER NOT NULL, modified_at INTEGER NOT NULL,
          revision INTEGER NOT NULL DEFAULT 1, device_id TEXT NOT NULL, deleted INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0,1))) STRICT;
        CREATE UNIQUE INDEX folders_live_name ON folders(name COLLATE NOCASE) WHERE deleted = 0;
        CREATE TABLE counters (name TEXT PRIMARY KEY NOT NULL, value INTEGER NOT NULL, modified_at INTEGER NOT NULL) STRICT;
        CREATE TABLE variables (name TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL, modified_at INTEGER NOT NULL) STRICT;
        INSERT INTO folders VALUES ('AAAAAAAA-AAAA-AAAA-AAAA-AAAAAAAAAAAA', 'Work', 1, 1, 3, 'dev', 0);
        INSERT INTO snippets (id, name, shortcut, content, created_at, modified_at, revision, device_id, folder_id, is_template) VALUES
          ('11111111-1111-1111-1111-111111111111', 'A', '/a', 'alpha', 1, 2, 4, 'dev', 'AAAAAAAA-AAAA-AAAA-AAAA-AAAAAAAAAAAA', 0),
          ('22222222-2222-2222-2222-222222222222', 'T', '/t', 'Hi {var:name}', 1, 1, 1, 'dev', NULL, 1);
        INSERT INTO counters VALUES ('invoice', 41, 1);
        INSERT INTO variables VALUES ('name', 'Anu', 1);
        PRAGMA user_version = 2;",
    );
    let store = open(&url);
    assert_eq!(store.current_schema_version().unwrap(), 3);
    let all = store.all().unwrap();
    assert_eq!(
        all.iter().map(|s| s.content.as_str()).collect::<Vec<_>>(),
        ["alpha", "Hi {var:name}"]
    );
    assert!(all[0].revision == 4 && all[0].folder.as_deref() == Some("Work") && all[1].is_template);
    assert_eq!(store.counter_value("invoice").unwrap(), 41);
    assert_eq!(
        store.variable_entries().unwrap(),
        [VariableEntry::new("name", "Anu")]
    );
    assert!(store.peers().unwrap().is_empty() && store.conflicts().unwrap().is_empty());
    // the default exclusions are seeded once on migration too
    let ids: HashSet<String> = store
        .excluded_apps()
        .unwrap()
        .into_iter()
        .map(|a| a.bundle_id)
        .collect();
    let defaults: HashSet<String> = SnippetStore::DEFAULT_EXCLUDED_APPS
        .iter()
        .map(|a| a.0.to_string())
        .collect();
    assert_eq!(ids, defaults);
    // existing folders and snippets are queued for the first sync, folders first; local-only variables aren't
    let changes = store.local_changes(0, 100).unwrap();
    assert_eq!(
        kinds(&changes),
        [
            SyncRecordKind::Folder,
            SyncRecordKind::Snippet,
            SyncRecordKind::Snippet
        ]
    );
    assert_eq!(changes[1].1.revision, 4);
}

// MARK: triggers

#[test]
fn local_changes_are_journaled_and_applied_remote_changes_are_not() {
    let store = open(&temp_db());
    assert_eq!(log_count(&store), 0);
    store.insert(&snip("/a")).unwrap();
    let mut edited = store.find("/a").unwrap().unwrap();
    edited.content = "v2".into();
    store.update(&edited).unwrap();
    store.set_variable("local", Some("x")).unwrap(); // local-only variable: not journaled
    let after_local = log_count(&store);
    assert_eq!(after_local, 2);
    let changes = store.local_changes(0, 10).unwrap();
    assert!(changes.len() == 1 && changes[0].1.revision == 2); // latest state per record
    assert_eq!(changes[0].0, after_local);

    let b = snip("/b");
    assert_eq!(
        store.apply_remote(&remote(&b, 1)).unwrap(),
        SyncApplyResult::Applied
    );
    assert_eq!(content_of(&store, "/b").as_deref(), Some("body"));
    assert_eq!(log_count(&store), after_local); // no echo
    assert_eq!(store.counts().unwrap().live, 2);

    store.set_variable("shared", Some("1")).unwrap();
    store.set_variable_flags("shared", true, false).unwrap();
    let v = store.local_changes(after_local, 10).unwrap();
    assert!(kinds(&v) == [SyncRecordKind::Variable] && v[0].1.id == "shared");
    store.set_variable("shared", None).unwrap(); // synced: tombstone
    assert!(!store.variables().unwrap().contains_key("shared"));
    assert!(
        store
            .local_changes(after_local, 10)
            .unwrap()
            .last()
            .unwrap()
            .1
            .deleted
    );
}

// MARK: apply_remote matrix

#[test]
fn apply_remote_follows_the_revision_rules() {
    let store = open(&temp_db());
    let s = snip_c("/s", "one");
    assert_eq!(
        store.apply_remote(&remote(&s, 1)).unwrap(),
        SyncApplyResult::Applied
    );
    assert_eq!(
        store.apply_remote(&remote(&s, 1)).unwrap(),
        SyncApplyResult::Unchanged
    ); // re-delivery

    let mut two = s.clone();
    two.content = "two".into();
    assert_eq!(
        store.apply_remote(&remote(&two, 2)).unwrap(),
        SyncApplyResult::Applied
    ); // local unchanged, remote newer
    let f = store.find("/s").unwrap().unwrap();
    assert!(f.content == "two" && f.revision == 2);
    assert_eq!(
        store.apply_remote(&remote(&s, 1)).unwrap(),
        SyncApplyResult::OlderIgnored
    ); // stale
    assert_eq!(content_of(&store, "/s").as_deref(), Some("two"));

    // both changed: local kept, remote stored as a conflict (deduplicated)
    let mut local = store.find("/s").unwrap().unwrap();
    local.content = "local edit".into();
    store.update(&local).unwrap(); // revision 3, unsynced
    let mut remote3 = s.clone();
    remote3.content = "remote edit".into();
    let SyncApplyResult::Conflict(id) = store.apply_remote(&remote(&remote3, 3)).unwrap() else {
        panic!("expected conflict")
    };
    assert_eq!(
        store.apply_remote(&remote(&remote3, 3)).unwrap(),
        SyncApplyResult::Conflict(id)
    );
    assert_eq!(content_of(&store, "/s").as_deref(), Some("local edit"));
    let c = store.conflicts().unwrap().remove(0);
    assert!(c.id == id && c.local.as_ref().unwrap().revision == 3 && c.remote.revision == 3);
    assert_eq!(store.conflicts().unwrap().len(), 1);

    // same content with a higher remote revision: unchanged, local revision catches up (silently)
    let seq = store.latest_local_sequence().unwrap();
    let same = store.find("/s").unwrap().unwrap();
    assert_eq!(
        store.apply_remote(&remote(&same, 7)).unwrap(),
        SyncApplyResult::Unchanged
    );
    assert!(
        store.find("/s").unwrap().unwrap().revision == 7
            && store.latest_local_sequence().unwrap() == seq
    );
    let same = store.find("/s").unwrap().unwrap();

    // tombstone from a peer, local unchanged since sync
    assert_eq!(
        store.apply_remote(&remote_deleted(&same, 8)).unwrap(),
        SyncApplyResult::Applied
    );
    assert!(store.find("/s").unwrap().is_none());
    assert_eq!(
        store.apply_remote(&remote(&two, 5)).unwrap(),
        SyncApplyResult::OlderIgnored
    ); // no resurrection

    // tombstone for a record never seen: stored, so an older live copy can't appear later
    let ghost = snip("/ghost");
    assert_eq!(
        store.apply_remote(&remote_deleted(&ghost, 2)).unwrap(),
        SyncApplyResult::Applied
    );
    assert_eq!(
        store.apply_remote(&remote(&ghost, 1)).unwrap(),
        SyncApplyResult::OlderIgnored
    );
    assert!(store.find("/ghost").unwrap().is_none());
}

#[test]
fn local_change_marked_synced_then_remote_newer_applies() {
    let store = open(&temp_db());
    store.insert(&snip_c("/m", "mine")).unwrap();
    let out = store.local_changes(0, 10).unwrap().remove(0).1;
    store.mark_synced(&out).unwrap();
    let mut next = store.find("/m").unwrap().unwrap();
    next.content = "peer".into();
    assert_eq!(
        store.apply_remote(&remote(&next, 2)).unwrap(),
        SyncApplyResult::Applied
    );
    assert_eq!(content_of(&store, "/m").as_deref(), Some("peer"));
}

#[test]
fn remote_shortcut_clash_becomes_a_conflict_not_an_overwrite() {
    let store = open(&temp_db());
    store.insert(&snip("/email")).unwrap();
    let r1 = store
        .apply_remote(&remote(&snip_c("/email", "theirs"), 1))
        .unwrap(); // duplicate shortcut
    let r2 = store.apply_remote(&remote(&snip_c("/e", "x"), 1)).unwrap(); // fires inside /email
    assert!(is_conflict(&r1) && is_conflict(&r2), "{r1:?} {r2:?}");
    assert_eq!(
        store
            .all()
            .unwrap()
            .iter()
            .map(|s| s.content.as_str())
            .collect::<Vec<_>>(),
        ["body"]
    );
    assert_eq!(store.conflicts().unwrap().len(), 2);
    // invalid payloads are rejected outright
    assert!(
        store
            .apply_remote(&remote(&snip("bad shortcut"), 1))
            .is_err()
    );
    let no_payload = SyncRecord::new(
        SyncRecordKind::Snippet,
        uuid_string(&uuid::Uuid::new_v4()),
        1,
        now(),
        "p",
        false,
        None,
    );
    assert!(store.apply_remote(&no_payload).is_err());
}

#[test]
fn folders_and_variables_sync() {
    let store = open(&temp_db());
    let fid = uuid::Uuid::new_v4();
    let folder_payload = |id: uuid::Uuid, name: &str| {
        let mut f = keyloom_core::Folder::new(name);
        f.id = id;
        payload::encode_folder(&f)
    };
    let folder = SyncRecord::new(
        SyncRecordKind::Folder,
        uuid_string(&fid),
        1,
        now(),
        "p",
        false,
        Some(folder_payload(fid, "Shared")),
    );
    assert_eq!(
        store.apply_remote(&folder).unwrap(),
        SyncApplyResult::Applied
    );
    let mut s = snip("/f");
    s.folder_id = Some(fid);
    assert_eq!(
        store.apply_remote(&remote(&s, 1)).unwrap(),
        SyncApplyResult::Applied
    );
    assert_eq!(
        store.find("/f").unwrap().unwrap().folder.as_deref(),
        Some("Shared")
    );
    let mut tomb = folder.clone();
    tomb.revision = 2;
    tomb.deleted = true;
    tomb.payload = None;
    tomb.base_revision = Some(1);
    assert_eq!(store.apply_remote(&tomb).unwrap(), SyncApplyResult::Applied);
    let f = store.find("/f").unwrap().unwrap();
    assert!(store.folders().unwrap().is_empty() && f.folder_id.is_none() && f.revision == 1);

    // a clashing folder name is a conflict
    store.create_folder("Mine").unwrap();
    let other = uuid::Uuid::new_v4();
    let clash = SyncRecord::new(
        SyncRecordKind::Folder,
        uuid_string(&other),
        1,
        now(),
        "p",
        false,
        Some(folder_payload(other, "mine")),
    );
    assert!(
        is_conflict(&store.apply_remote(&clash).unwrap()),
        "expected folder conflict"
    );

    let v = SyncRecord::new(
        SyncRecordKind::Variable,
        "token",
        1,
        now(),
        "p",
        false,
        Some(payload::encode_variable("token", "s3cret", Some(true))),
    );
    assert_eq!(store.apply_remote(&v).unwrap(), SyncApplyResult::Applied);
    let token = store
        .variable_entries()
        .unwrap()
        .into_iter()
        .find(|v| v.name == "token");
    assert_eq!(
        token,
        Some(VariableEntry::with_flags("token", "s3cret", true, true))
    );
}

// MARK: conflict resolution

fn make_conflict(store: &SnippetStore) -> (uuid::Uuid, Snippet) {
    let s = snip_c("/c", "base");
    store.apply_remote(&remote(&s, 1)).unwrap();
    let mut local = store.find("/c").unwrap().unwrap();
    local.content = "local".into();
    store.update(&local).unwrap();
    let mut r = s.clone();
    r.content = "remote".into();
    let SyncApplyResult::Conflict(id) = store.apply_remote(&remote(&r, 2)).unwrap() else {
        panic!("no conflict")
    };
    (id, s)
}

#[test]
fn resolve_keep_local_re_sends_local_above_remote() {
    let store = open(&temp_db());
    let (id, s) = make_conflict(&store);
    let seq = store.latest_local_sequence().unwrap();
    store
        .resolve_conflict(&id, SyncConflictResolution::KeepLocal)
        .unwrap();
    assert!(store.conflicts().unwrap().is_empty());
    let c = store.find("/c").unwrap().unwrap();
    assert!(c.content == "local" && c.revision == 3);
    let sent = store.local_changes(seq, 10).unwrap();
    assert!(sent.len() == 1 && sent[0].1.revision == 3);
    let mut r = s.clone();
    r.content = "remote".into();
    assert_eq!(
        store.apply_remote(&remote(&r, 2)).unwrap(),
        SyncApplyResult::OlderIgnored
    ); // resolved re-delivery
    assert!(
        store
            .resolve_conflict(&id, SyncConflictResolution::KeepLocal)
            .is_err()
    );
}

#[test]
fn resolve_keep_remote_writes_remote_as_new_edit() {
    let store = open(&temp_db());
    let (id, _) = make_conflict(&store);
    store
        .resolve_conflict(&id, SyncConflictResolution::KeepRemote)
        .unwrap();
    let c = store.find("/c").unwrap().unwrap();
    assert!(c.content == "remote" && c.revision == 3);
    assert_eq!(
        store
            .local_changes(0, 10)
            .unwrap()
            .last()
            .unwrap()
            .1
            .revision,
        3
    );
}

#[test]
fn resolve_keep_both_adds_a_disabled_conflict_copy() {
    let store = open(&temp_db());
    let (id, _) = make_conflict(&store);
    store
        .resolve_conflict(&id, SyncConflictResolution::KeepBoth)
        .unwrap();
    let all = store.all().unwrap();
    assert_eq!(all.len(), 2);
    assert_eq!(content_of(&store, "/c").as_deref(), Some("local"));
    let copy = all.iter().find(|s| s.shortcut != "/c").unwrap();
    assert!(
        copy.content == "remote"
            && !copy.enabled
            && copy.shortcut.starts_with("conflict-")
            && copy.name.ends_with("(conflict copy)")
    );
    let entries: Vec<(String, Trigger)> = all
        .iter()
        .map(|s| (s.shortcut.clone(), s.trigger))
        .collect();
    assert!(rules::conflicts(&entries, None).is_empty());
}

#[test]
fn keep_remote_refuses_a_clashing_shortcut() {
    let store = open(&temp_db());
    store.insert(&snip("/dup")).unwrap();
    let SyncApplyResult::Conflict(id) = store
        .apply_remote(&remote(&snip_c("/dup", "theirs"), 1))
        .unwrap()
    else {
        panic!("expected conflict")
    };
    assert!(
        store
            .resolve_conflict(&id, SyncConflictResolution::KeepRemote)
            .is_err()
    );
    store
        .resolve_conflict(&id, SyncConflictResolution::KeepBoth)
        .unwrap(); // safe: new id + free shortcut
    assert!(store.all().unwrap().len() == 2 && store.conflicts().unwrap().is_empty());
}

// MARK: peers

#[test]
fn peers_are_upserted_and_removed_without_losing_their_sequence() {
    let store = open(&temp_db());
    let seen = chrono::DateTime::from_timestamp(1000, 0);
    store
        .upsert_peer(&SyncPeer::new("d1", "Laptop", 5, seen, false))
        .unwrap();
    store
        .upsert_peer(&SyncPeer::new("d1", "MacBook", 3, None, false))
        .unwrap(); // never backwards
    assert_eq!(
        store.peers().unwrap(),
        [SyncPeer::new("d1", "MacBook", 5, None, false)]
    );
    store.remove_peer("d1").unwrap();
    let p = store.peers().unwrap().remove(0);
    assert!(p.removed && p.last_sequence == 5);
    assert!(store.remove_peer("missing").is_err());
    assert!(!store.sync_device_id().is_empty());
    store.set_sync_device_name("  Office Mac ").unwrap();
    assert_eq!(
        store.sync_device_name().unwrap().as_deref(),
        Some("Office Mac")
    );
}

#[test]
fn peer_key_epochs_never_move_backwards() {
    let store = open(&temp_db());
    let mut p = SyncPeer::new("d1", "A", 1, None, false);
    p.key_epoch = 3;
    store.upsert_peer(&p).unwrap();
    p.key_epoch = 2;
    store.upsert_peer(&p).unwrap();
    assert_eq!(store.peers().unwrap()[0].key_epoch, 3);
    assert!(
        store
            .upsert_peer(&SyncPeer::new("bad id", "x", 0, None, false))
            .is_err()
    );
}

// MARK: backup and restore

#[test]
fn backup_validate_and_restore_keep_the_original() {
    let url = temp_db();
    let mut store = open(&url);
    store.insert(&snip("/one")).unwrap();
    store.create_folder("Empty").unwrap();
    let backup = url.parent().unwrap().join("backups/backup.sqlite3"); // never next to the source
    std::fs::create_dir_all(backup.parent().unwrap()).unwrap();
    store.backup(&backup, false, false).unwrap();
    assert!(store.backup(&backup, false, false).is_err()); // never overwrites
    assert_eq!(mode_of(&backup), 0o600);
    let info = SnippetStore::validate_backup(&backup).unwrap();
    assert!(info.snippets == 1 && info.folders == 1 && info.schema == SnippetStore::SCHEMA_VERSION);

    store.insert(&snip("/two")).unwrap();
    store.close();
    let kept = SnippetStore::restore(&backup, &url).unwrap();
    assert!(
        kept.file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("keyloom.sqlite3.before-restore-")
    );
    let shortcuts = |p: &Path| {
        open(p)
            .all()
            .unwrap()
            .into_iter()
            .map(|s| s.shortcut)
            .collect::<Vec<_>>()
    };
    assert_eq!(shortcuts(&kept), ["/one", "/two"]); // original kept intact
    assert_eq!(shortcuts(&url), ["/one"]);
    assert_eq!(mode_of(&url), 0o600);
    let kept2 = SnippetStore::restore(&backup, &url).unwrap(); // second restore: distinct name
    assert!(kept2 != kept && kept.exists());
}

#[test]
fn corrupt_or_foreign_backup_is_rejected_without_touching_the_live_database() {
    let url = temp_db();
    open(&url).insert(&snip("/live")).unwrap();
    let dir = url.parent().unwrap();
    let before = std::fs::read(&url).unwrap();

    let garbage = dir.join("garbage.sqlite3");
    std::fs::write(&garbage, vec![0x5A; 8192]).unwrap();
    assert!(SnippetStore::restore(&garbage, &url).is_err());

    let foreign = dir.join("foreign.sqlite3");
    sql(&foreign, "CREATE TABLE x (y)");
    assert!(SnippetStore::validate_backup(&foreign).is_err()); // schema 0

    let newer = dir.join("newer.sqlite3");
    drop(open(&newer));
    sql(&newer, "PRAGMA user_version = 99");
    assert_eq!(
        SnippetStore::restore(&newer, &url).err(),
        Some(StoreError::NewerSchema {
            found: 99,
            supported: SnippetStore::SCHEMA_VERSION
        })
    );

    assert_eq!(std::fs::read(&url).unwrap(), before);
    let leftovers: Vec<_> = names_in(dir)
        .into_iter()
        .filter(|n| n.contains("before-restore") || n.ends_with(".tmp"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

// MARK: archives, variables, exclusions

#[test]
fn selective_export_leaves_sensitive_variables_out_unless_named() {
    let store = open(&temp_db());
    let mut a = snip("/a");
    a.folder = Some("Work".into());
    store.insert(&a).unwrap();
    store.insert(&snip("/b")).unwrap();
    store.create_folder("Empty").unwrap();
    store.set_variable("name", Some("Anu")).unwrap();
    store.set_variable("token", Some("s3cret")).unwrap();
    store.set_variable_flags("token", false, true).unwrap();
    store.set_counter("invoice", Some(7)).unwrap();

    let id = store.find("/a").unwrap().unwrap().id;
    let partial = store
        .export_archive(Some(&HashSet::from([id])), false, &set(&["name"]), false)
        .unwrap();
    assert_eq!(
        partial
            .snippets
            .iter()
            .map(|s| s.shortcut.as_str())
            .collect::<Vec<_>>(),
        ["/a"]
    );
    assert_eq!(partial.folders, Some(vec!["Work".to_string()]));
    let m = |pairs: &[(&str, &str)]| {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect::<BTreeMap<_, _>>()
    };
    assert_eq!(partial.variables, Some(m(&[("name", "Anu")])));
    assert!(
        partial.counters.is_none() && partial.metadata.as_ref().unwrap().selective == Some(true)
    );

    let full = store
        .export_archive(None, true, &set(&["name", "token"]), true)
        .unwrap();
    assert_eq!(full.snippets.len(), 2);
    assert_eq!(
        full.folders,
        Some(vec!["Empty".to_string(), "Work".to_string()])
    );
    assert_eq!(
        full.variables,
        Some(m(&[("name", "Anu"), ("token", "s3cret")]))
    );
    assert_eq!(
        full.counters,
        Some(BTreeMap::from([("invoice".to_string(), 7)]))
    );
    assert_eq!(full.metadata.as_ref().unwrap().selective, Some(false));

    // import: variables and counters only when asked; counters never go down
    let other = open(&temp_db());
    other.set_counter("invoice", Some(10)).unwrap();
    let decoded = SnippetArchive::decode(&full.encode()).unwrap();
    other.import_archive(&decoded, false, false, false).unwrap();
    assert!(
        other.variables().unwrap().is_empty()
            && other.counter_value("invoice").unwrap() == 10
            && other.all().unwrap().len() == 2
    );
    let third = open(&temp_db());
    third.set_counter("invoice", Some(3)).unwrap();
    third.import_archive(&decoded, true, true, true).unwrap();
    assert!(third.all().unwrap().is_empty() && third.variables().unwrap().is_empty());
    third.import_archive(&decoded, true, true, false).unwrap();
    assert_eq!(
        third.variables().unwrap(),
        m(&[("name", "Anu"), ("token", "s3cret")])
    );
    assert_eq!(third.counter_value("invoice").unwrap(), 7);
    let mut bad = SnippetArchive::new(vec![]);
    bad.variables = Some(m(&[("1bad", "x")]));
    assert!(third.import_archive(&bad, true, false, false).is_err());
}

#[test]
fn variable_flags_and_excluded_apps() {
    let store = open(&temp_db());
    store.set_variable("v", Some("1")).unwrap();
    store.set_variable_flags("v", true, true).unwrap();
    assert_eq!(
        store.variable_entries().unwrap(),
        [VariableEntry::with_flags("v", "1", true, true)]
    );
    assert!(store.set_variable_flags("missing", true, false).is_err());
    store.set_variable("v", None).unwrap();
    store.set_variable("v", Some("2")).unwrap(); // revived from tombstone
    assert_eq!(
        store.variables().unwrap(),
        BTreeMap::from([("v".to_string(), "2".to_string())])
    );

    let keep = "org.gnome.seahorse.Application";
    for (id, _) in SnippetStore::DEFAULT_EXCLUDED_APPS {
        if id != keep {
            store.set_excluded(id, "", false).unwrap();
        }
    }
    store
        .set_excluded("com.example.Term", "Terminal", true)
        .unwrap();
    store
        .set_excluded(keep, "Passwords and Keys", true)
        .unwrap();
    store
        .set_excluded("com.example.Term", "Terminal", true)
        .unwrap(); // idempotent
    let ids = |s: &SnippetStore| {
        s.excluded_apps()
            .unwrap()
            .into_iter()
            .map(|a| a.bundle_id)
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(&store), [keep, "com.example.Term"]);
    store.set_excluded("com.example.Term", "", false).unwrap();
    assert_eq!(
        store
            .excluded_apps()
            .unwrap()
            .into_iter()
            .map(|a| a.name)
            .collect::<Vec<_>>(),
        ["Passwords and Keys"]
    );
    assert!(store.set_excluded("bad id", "x", true).is_err());
}

// MARK: security review follow-ups

#[test]
fn combining_mark_floods_hit_the_utf16_caps() {
    // S-02
    let store = open(&temp_db());
    let zalgo = format!("a{}", "\u{0301}".repeat(100_000)); // 1 character, 100,001 UTF-16 units
    assert_eq!(rules::char_count(&zalgo), 1);
    assert!(store.insert(&snip_c("/z", &zalgo)).is_err());
    assert!(store.set_variable("z", Some(&zalgo)).is_err());
    assert!(
        store
            .create_folder(&format!("f{}", "\u{0301}".repeat(1_000)))
            .is_err()
    );
}

#[test]
fn sensitive_variables_are_never_journaled_or_backed_up_by_default() {
    // S-18
    let url = temp_db();
    let store = open(&url);
    store.set_variable("key", Some("s3cret")).unwrap();
    store.set_variable_flags("key", true, true).unwrap();
    store.set_variable("key", Some("s3cret2")).unwrap();
    assert!(store.local_changes(0, 10).unwrap().is_empty());
    store.set_variable_flags("key", true, false).unwrap(); // opting out of sensitive queues it
    assert_eq!(
        store
            .local_changes(0, 10)
            .unwrap()
            .into_iter()
            .map(|c| c.1.id)
            .collect::<Vec<_>>(),
        ["key"]
    );
    store.set_variable_flags("key", true, true).unwrap();
    assert!(store.local_changes(0, 10).unwrap().is_empty()); // skipped even if journaled earlier

    let backups = url.parent().unwrap().join("backups"); // never next to the source
    std::fs::create_dir_all(&backups).unwrap();
    let plain = backups.join("plain.sqlite3");
    store.backup(&plain, false, false).unwrap();
    assert!(!file_contains(&plain, "s3cret2"));
    assert!(open(&plain).variables().unwrap().is_empty());
    let full = backups.join("full.sqlite3");
    store.backup(&full, true, false).unwrap();
    assert_eq!(
        open(&full).variables().unwrap(),
        BTreeMap::from([("key".to_string(), "s3cret2".to_string())])
    );
}

#[test]
fn deleting_a_record_erases_its_conflict_copies() {
    // S-19
    let url = temp_db();
    let mut store = open(&url);
    store.insert(&snip("/dup")).unwrap();
    store
        .apply_remote(&remote(&snip_c("/other", "remote-secret-body"), 1))
        .unwrap(); // applied
    let other = store.find("/other").unwrap().unwrap();
    let mut local = other.clone();
    local.content = "local-secret-body".into();
    store.update(&local).unwrap();
    let mut r = other.clone();
    r.content = "remote-secret-2".into();
    assert!(
        is_conflict(&store.apply_remote(&remote(&r, 2)).unwrap()),
        "expected conflict"
    );
    store.delete(&other.id).unwrap();
    assert!(store.conflicts().unwrap().is_empty());
    store.close();
    assert!(!file_contains(&url, "remote-secret-2") && !file_contains(&url, "local-secret-body"));
}

#[test]
fn sync_applying_marker_never_survives() {
    // S-20
    let url = temp_db();
    let mut store = open(&url);
    assert!(
        store
            .apply_remote(&remote(&snip("bad shortcut"), 1))
            .is_err()
    );
    let db = raw(&url);
    let marker = |db: &rusqlite::Connection| {
        db.query_row("SELECT 1 FROM meta WHERE key = 'sync_applying'", [], |_| {
            Ok(())
        })
        .is_ok()
    };
    assert!(!marker(&db));
    db.execute_batch("INSERT INTO meta VALUES ('sync_applying', '1')")
        .unwrap(); // left behind by a bug
    store.close();
    let reopened = open(&url);
    assert!(!marker(&db));
    reopened.insert(&snip("/after")).unwrap();
    assert_eq!(reopened.local_changes(0, 10).unwrap().len(), 1);
}

#[test]
fn owner_only_files_and_private_directories() {
    // S-08
    use std::os::unix::fs::{DirBuilderExt, symlink};
    let dir = std::env::temp_dir().join(format!("keyloom-tests-{}", uuid::Uuid::new_v4()));
    std::fs::DirBuilder::new().mode(0o755).create(&dir).unwrap();
    std::fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let mut store = open(&dir.join("keyloom.sqlite3"));
    assert_eq!(mode_of(&dir), 0o700); // tightened
    store.close();

    let out = dir.join("export.json");
    OwnerOnlyFile::write(b"one", &out).unwrap();
    OwnerOnlyFile::write(b"two", &out).unwrap(); // atomic replace
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "two");
    assert_eq!(mode_of(&out), 0o600);
    let target = dir.join("target");
    let link = dir.join("link.sqlite3");
    std::fs::write(&target, b"x").unwrap();
    symlink(&target, &link).unwrap();
    assert!(OwnerOnlyFile::create_if_needed(&link).is_err()); // never follows a symlink
    // A directory owned by someone else is refused (as root, e.g. in the build container, everything is "ours" and
    // would be tightened instead, so the check is skipped there).
    if rustix::process::getuid().as_raw() != 0 {
        assert!(OwnerOnlyFile::ensure_private_directory(Path::new("/usr")).is_err());
    }
}

// MARK: base_revision (concurrent edits)

/// A snippet both sides have synced at revision 1, then edited locally to revision 2 (S = 1, L = 2).
fn edited_since_sync(store: &SnippetStore) -> Snippet {
    let s = snip_c("/k", "base");
    assert_eq!(
        store.apply_remote(&remote(&s, 1)).unwrap(),
        SyncApplyResult::Applied
    );
    let mut local = store.find("/k").unwrap().unwrap();
    local.content = "local".into();
    store.update(&local).unwrap();
    s
}

fn based(mut r: SyncRecord, base: Option<i64>) -> SyncRecord {
    r.base_revision = base;
    r
}

#[test]
fn concurrent_edit_with_higher_remote_revision_is_a_conflict() {
    let store = open(&temp_db());
    let s = edited_since_sync(&store);
    let mut r = s.clone();
    r.content = "remote".into();
    // remote edited twice from 1 (revision 3, base 1) while we edited once (revision 2): never a silent overwrite
    let SyncApplyResult::Conflict(id) = store.apply_remote(&based(remote(&r, 3), Some(1))).unwrap()
    else {
        panic!("expected conflict")
    };
    assert_eq!(content_of(&store, "/k").as_deref(), Some("local"));
    assert_eq!(
        store.apply_remote(&based(remote(&r, 3), Some(1))).unwrap(),
        SyncApplyResult::Conflict(id)
    ); // one row
    assert_eq!(store.conflicts().unwrap().len(), 1);
}

#[test]
fn remote_built_on_our_revision_is_applied() {
    let store = open(&temp_db());
    let s = edited_since_sync(&store);
    let mut r = s.clone();
    r.content = "remote saw local".into();
    assert_eq!(
        store.apply_remote(&based(remote(&r, 3), Some(2))).unwrap(),
        SyncApplyResult::Applied
    );
    let k = store.find("/k").unwrap().unwrap();
    assert!(k.content == "remote saw local" && k.revision == 3);
    // and a tombstone built on our version deletes
    let current = store.find("/k").unwrap().unwrap();
    let mut mine = current.clone();
    mine.content = "again".into();
    store.update(&mine).unwrap(); // L = 4, S = 3
    assert_eq!(
        store
            .apply_remote(&based(remote_deleted(&current, 5), Some(4)))
            .unwrap(),
        SyncApplyResult::Applied
    );
    assert!(store.find("/k").unwrap().is_none());
}

#[test]
fn old_client_without_base_revision_gets_a_conflict_when_local_changed() {
    let store = open(&temp_db());
    let s = edited_since_sync(&store);
    let mut r = s.clone();
    r.content = "old client".into();
    assert!(is_conflict(&store.apply_remote(&remote(&r, 5)).unwrap()));
    assert_eq!(
        store
            .apply_remote(&based(remote_deleted(&r, 1), None))
            .unwrap(),
        SyncApplyResult::OlderIgnored
    ); // ≤ S
    // tombstone not built on our version: conflict too
    assert!(is_conflict(
        &store
            .apply_remote(&based(remote_deleted(&s, 4), Some(1)))
            .unwrap()
    ));
    assert_eq!(content_of(&store, "/k").as_deref(), Some("local"));
}

#[test]
fn same_revision_different_content_conflicts_even_after_mark_synced() {
    let store = open(&temp_db());
    store.insert(&snip_c("/q", "mine")).unwrap();
    let out = store.local_changes(0, 10).unwrap().remove(0);
    assert!(out.1.base_revision.is_none());
    store.mark_synced(&out.1).unwrap();
    let mut theirs = store.find("/q").unwrap().unwrap();
    theirs.content = "theirs".into();
    assert!(is_conflict(
        &store.apply_remote(&remote(&theirs, 1)).unwrap()
    ));
    // mark_synced never moves backwards; local_changes reports S as the base
    let mut edit = store.find("/q").unwrap().unwrap();
    edit.content = "mine 2".into();
    store.update(&edit).unwrap();
    store.mark_synced(&out.1).unwrap();
    let next = store.local_changes(out.0, 10).unwrap().remove(0);
    assert!(next.1.base_revision == Some(1) && next.1.revision == 2);
    assert!(store.latest_local_sequence().unwrap() >= next.0);
}

#[test]
fn local_changes_cover_every_local_record_in_order_with_tombstones() {
    let store = open(&temp_db());
    for s in ["/1", "/2", "/3"] {
        store.insert(&snip(s)).unwrap();
    }
    store
        .delete(&store.find("/2").unwrap().unwrap().id)
        .unwrap();
    let all = store.local_changes(0, 100).unwrap();
    let seqs: Vec<i64> = all.iter().map(|c| c.0).collect();
    let mut sorted = seqs.clone();
    sorted.sort();
    assert!(all.len() == 3 && seqs == sorted);
    assert!(all.iter().filter(|c| c.1.deleted).count() == 1 && all.last().unwrap().1.deleted);
    let page = store.local_changes(0, 2).unwrap();
    assert_eq!(page.len(), 2);
    assert_eq!(store.local_changes(page[1].0, 10).unwrap().len(), 1);
    assert!(
        SnippetStore::is_valid_device_id(store.sync_device_id())
            && store.sync_device_id().len() == 32
    );
    assert!(
        !SnippetStore::is_valid_device_id("has space")
            && !SnippetStore::is_valid_device_id(&"a".repeat(65))
    );
    // removed peers stay removed and are listed
    store
        .upsert_peer(&SyncPeer::new("d-1", "A", 1, None, false))
        .unwrap();
    store.remove_peer("d-1").unwrap();
    store
        .upsert_peer(&SyncPeer::new("d-1", "A2", 2, None, false))
        .unwrap();
    assert_eq!(
        store.peers().unwrap(),
        [SyncPeer::new("d-1", "A2", 2, None, true)]
    );
}

#[test]
fn unchanged_local_copy_still_conflicts_with_an_edit_that_never_saw_it() {
    let store = open(&temp_db());
    let s = snip_c("/u", "v1");
    store.apply_remote(&remote(&s, 1)).unwrap();
    let mut v2 = s.clone();
    v2.content = "v2 from device A".into();
    assert_eq!(
        store.apply_remote(&remote(&v2, 2)).unwrap(),
        SyncApplyResult::Applied
    ); // L = S = 2
    let mut c = s.clone();
    c.content = "device C edited from 1".into();
    assert!(
        is_conflict(&store.apply_remote(&based(remote(&c, 3), Some(1))).unwrap()),
        "base < L must conflict"
    );
    assert!(
        is_conflict(&store.apply_remote(&based(remote(&c, 4), None)).unwrap()),
        "nil base must conflict"
    );
    assert_eq!(
        content_of(&store, "/u").as_deref(),
        Some("v2 from device A")
    );
    let mut later = s.clone();
    later.content = "built on 3, which we missed".into();
    assert_eq!(
        store
            .apply_remote(&based(remote(&later, 5), Some(3)))
            .unwrap(),
        SyncApplyResult::Applied
    ); // base > L
    assert_eq!(
        content_of(&store, "/u").as_deref(),
        Some("built on 3, which we missed")
    );
}

/// I-6: keep-remote on a record with no local row stores both hashes ("old,remote") at the remote revision. A later
/// edit built on that tombstone (base_hash = the tombstone's hash) must apply, not become a spurious conflict.
#[test]
fn keep_remote_of_a_deleted_record_then_an_edit_on_it_applies_without_a_conflict() {
    let store = open(&temp_db());
    let s = snip_c("/g", "base");
    assert_eq!(
        store.apply_remote(&remote(&s, 1)).unwrap(),
        SyncApplyResult::Applied
    ); // S = 1
    let mut local = store.find("/g").unwrap().unwrap();
    local.content = "local".into();
    store.update(&local).unwrap(); // L = 2
    let tombstone = remote_snippet(&s, 3, true, "peer", Some(Some(1)));
    let SyncApplyResult::Conflict(id) = store.apply_remote(&tombstone).unwrap() else {
        panic!("expected a conflict")
    };
    store
        .exec(&format!(
            "DELETE FROM snippets WHERE id = '{}'",
            uuid_string(&s.id)
        ))
        .unwrap(); // no local row left
    store
        .resolve_conflict(&id, SyncConflictResolution::KeepRemote)
        .unwrap();
    assert!(
        store
            .sync_state(SyncRecordKind::Snippet, &uuid_string(&s.id))
            .unwrap()
            .unwrap()
            .1
            .contains(',')
    );
    let mut revived = s.clone();
    revived.content = "revived".into();
    let mut edit = remote_snippet(&revived, 4, false, "peer", Some(Some(3)));
    edit.base_hash = Some(SnippetStore::content_hash(&tombstone).unwrap());
    assert_eq!(store.apply_remote(&edit).unwrap(), SyncApplyResult::Applied);
    assert!(
        store.conflicts().unwrap().is_empty()
            && content_of(&store, "/g").as_deref() == Some("revived")
    );
}
