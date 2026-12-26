//! Port of `SensitiveBackupTests.swift`. SA3-2: a backup without sensitive variables must hold no trace of their
//! values, including sync conflict copies and synced hashes, even when the variable became sensitive after the
//! conflict was recorded.

use super::*;
use crate::store::now;
use base64::Engine;

fn backup_url() -> PathBuf {
    let url = temp_path("keyloom-sb", "keyloom.sqlite3");
    std::fs::create_dir_all(url.parent().unwrap()).unwrap();
    url
}

fn remote_variable(name: &str, value: &str, revision: i64) -> SyncRecord {
    let mut r = SyncRecord::new(
        SyncRecordKind::Variable,
        name,
        revision,
        now(),
        "peer",
        false,
        Some(payload::encode_variable(name, value, Some(false))),
    );
    r.base_revision = (revision > 1).then_some(revision - 1);
    r
}

/// Synced non-sensitive variable edited here and by a peer: an unresolved conflict holding both values.
fn make_variable_conflict(store: &SnippetStore, name: &str, local: &str, remote: &str) {
    assert_eq!(
        store
            .apply_remote(&remote_variable(name, &format!("base-{name}"), 1))
            .unwrap(),
        SyncApplyResult::Applied
    );
    store.set_variable(name, Some(local)).unwrap();
    assert!(
        is_conflict(
            &store
                .apply_remote(&remote_variable(name, remote, 2))
                .unwrap()
        ),
        "no conflict"
    );
}

/// Conflict copies store the payload as base64 inside JSON, so the remote secret is searched in that encoded form.
fn encoded_payload(name: &str, value: &str) -> String {
    base64::engine::general_purpose::STANDARD.encode(payload::encode_variable(
        name,
        value,
        Some(false),
    ))
}

fn remote_value(conflict: Option<&SyncConflict>) -> Option<String> {
    let bytes = conflict?.remote.payload.as_ref()?;
    Some(payload::decode_variable(bytes).ok()?.1)
}

const LOCAL_SECRET: &str = "local-sekrit-7f3a";
const REMOTE_SECRET: &str = "remote-sekrit-9b2c";

/// `token` conflicts and is then marked sensitive; `client` conflicts and stays non-sensitive.
fn store_with_conflicts() -> SnippetStore {
    let store = open(&temp_path("keyloom-sb", "keyloom.sqlite3"));
    make_variable_conflict(&store, "token", LOCAL_SECRET, REMOTE_SECRET);
    make_variable_conflict(&store, "client", "local-acme", "remote-acme");
    store.set_variable_flags("token", true, true).unwrap();
    let ids: std::collections::HashSet<String> = store
        .conflicts()
        .unwrap()
        .into_iter()
        .map(|c| c.record_id)
        .collect();
    assert_eq!(ids, set(&["token", "client"]));
    store
}

#[test]
fn backup_without_sensitive_drops_conflict_copies_of_variables_marked_sensitive_later() {
    let store = store_with_conflicts();
    let plain = backup_url();
    store.backup(&plain, false, false).unwrap();
    assert_eq!(
        scalar(
            &plain,
            "SELECT COUNT(*) FROM sync_conflicts WHERE kind = 'variable' AND record_id = 'token'"
        ),
        Some(0)
    );
    assert_eq!(
        scalar(
            &plain,
            "SELECT COUNT(*) FROM sync_state WHERE kind = 'variable' AND record_id = 'token'"
        ),
        Some(0)
    );
    assert_eq!(
        scalar(
            &plain,
            "SELECT COUNT(*) FROM variables WHERE name = 'token'"
        ),
        Some(0)
    );
    assert!(!file_contains(&plain, LOCAL_SECRET) && !file_contains(&plain, REMOTE_SECRET));
    assert!(!file_contains(
        &plain,
        &encoded_payload("token", REMOTE_SECRET)
    ));
    assert_eq!(
        scalar(
            &plain,
            "SELECT COUNT(*) FROM sync_conflicts WHERE kind = 'variable' AND record_id = 'client' AND resolved = 0"
        ),
        Some(1)
    );
    let conflicts = open(&plain).conflicts().unwrap();
    assert_eq!(
        remote_value(conflicts.iter().find(|c| c.record_id == "client")).as_deref(),
        Some("remote-acme")
    );
}

#[test]
fn backup_with_sensitive_keeps_the_conflict_copy() {
    let store = store_with_conflicts();
    let full = backup_url();
    store.backup(&full, true, false).unwrap();
    assert_eq!(
        scalar(
            &full,
            "SELECT COUNT(*) FROM sync_conflicts WHERE kind = 'variable' AND record_id = 'token' AND resolved = 0"
        ),
        Some(1)
    );
    assert!(file_contains(&full, LOCAL_SECRET)); // the variable itself, stored as plain text
    assert!(file_contains(
        &full,
        &encoded_payload("token", REMOTE_SECRET)
    )); // proves the encoded search can match
    let conflicts = open(&full).conflicts().unwrap();
    let ids: std::collections::HashSet<String> =
        conflicts.iter().map(|c| c.record_id.clone()).collect();
    assert_eq!(ids, set(&["token", "client"]));
    assert_eq!(
        remote_value(conflicts.iter().find(|c| c.record_id == "token")).as_deref(),
        Some(REMOTE_SECRET)
    );
}

#[test]
fn restoring_a_filtered_backup_keeps_non_sensitive_conflicts() {
    let store = store_with_conflicts();
    let plain = backup_url();
    store.backup(&plain, false, false).unwrap();
    let live = temp_db();
    open(&live)
        .insert(&snippet("other", ";other", "other library"))
        .unwrap();
    SnippetStore::restore(&plain, &live).unwrap();
    let restored = open(&live);
    let conflicts = restored.conflicts().unwrap();
    assert_eq!(
        conflicts
            .iter()
            .map(|c| c.record_id.as_str())
            .collect::<Vec<_>>(),
        ["client"]
    );
    assert_eq!(
        restored
            .variable_entries()
            .unwrap()
            .into_iter()
            .map(|v| v.name)
            .collect::<Vec<_>>(),
        ["client"]
    );
    assert_eq!(
        remote_value(conflicts.first()).as_deref(),
        Some("remote-acme")
    );
}

/// Synced variable `pin` at local revision 2: applied from a peer at revision 1, then marked sensitive here (+1).
fn sensitive_pin() -> SnippetStore {
    let store = open(&temp_db());
    assert_eq!(
        store
            .apply_remote(&remote_variable("pin", "base", 1))
            .unwrap(),
        SyncApplyResult::Applied
    );
    store.set_variable_flags("pin", true, true).unwrap();
    store
}

#[test]
fn non_conflicting_remote_update_keeps_the_local_sensitive_flag() {
    let store = sensitive_pin();
    // Built on our revision 2 (base 2, no base hash): the "local changed since sync" branch applies it.
    assert_eq!(
        store
            .apply_remote(&remote_variable("pin", "peer-value", 3))
            .unwrap(),
        SyncApplyResult::Applied
    );
    let pin = store
        .variable_entries()
        .unwrap()
        .into_iter()
        .find(|v| v.name == "pin")
        .unwrap();
    assert_eq!(pin.value, "peer-value");
    assert!(pin.sensitive); // the peer's payload (sensitive: false) must not clear it
}

#[test]
fn keep_remote_resolution_keeps_the_local_sensitive_flag() {
    let store = sensitive_pin();
    // Built on revision 1 while we are at 2: a concurrent edit, so it must be a conflict.
    assert!(
        is_conflict(
            &store
                .apply_remote(&remote_variable("pin", "peer-value", 2))
                .unwrap()
        ),
        "expected a conflict"
    );
    let conflict = store
        .conflicts()
        .unwrap()
        .into_iter()
        .find(|c| c.record_id == "pin")
        .unwrap();
    store
        .resolve_conflict(&conflict.id, SyncConflictResolution::KeepRemote)
        .unwrap();
    let pin = store
        .variable_entries()
        .unwrap()
        .into_iter()
        .find(|v| v.name == "pin")
        .unwrap();
    assert_eq!(pin.value, "peer-value");
    assert!(pin.sensitive);
    assert!(store.conflicts().unwrap().is_empty());
}

/// The target folder may be cloud-synced: the unstripped copy and its journal must never be created there. macOS
/// proves it with an ACL that forbids deleting entries (anything made there would stay behind); Linux has no such
/// ACL without extra tools, so this checks that nothing but the backup is left and that the temp file was made next
/// to the source database (its folder holds no leftover either).
#[test]
fn backup_without_sensitive_never_stages_the_full_copy_in_the_target_folder() {
    let source = temp_db();
    let store = open(&source);
    store
        .set_variable_with_flags("token", LOCAL_SECRET, Some(false), Some(true))
        .unwrap();
    let target = backup_url();
    let folder = target.parent().unwrap();
    store.backup(&target, false, false).unwrap();
    assert_eq!(
        names_in(folder),
        [target.file_name().unwrap().to_string_lossy().to_string()]
    );
    assert!(!file_contains(&target, LOCAL_SECRET));
    assert_eq!(
        scalar(
            &target,
            "SELECT count(*) FROM variables WHERE sensitive = 1"
        ),
        Some(0)
    );
    let source_names = names_in(source.parent().unwrap());
    assert!(
        source_names
            .iter()
            .all(|n| !n.ends_with(".tmp") && !n.ends_with("-journal")),
        "{source_names:?}"
    );
}
