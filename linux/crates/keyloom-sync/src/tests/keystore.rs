//! Key stores: in-memory and the owner-only file fallback. The Secret Service store is never touched by tests.

use std::os::unix::fs::{PermissionsExt, symlink};

use keyloom_core::Paths;

use super::support::make_temp_folder;
use crate::*;

#[test]
fn in_memory_store_saves_loads_and_deletes() {
    let store = InMemoryKeyStore::new(None);
    assert_eq!(store.load().unwrap(), None);
    let k = SyncKeyring::generate();
    store.save(&k).unwrap();
    assert_eq!(store.load().unwrap(), Some(k));
    store.delete().unwrap();
    assert_eq!(store.load().unwrap(), None);
}

#[test]
fn file_store_is_owner_only_and_round_trips_the_password_key() {
    let home = make_temp_folder();
    let paths = Paths::from_env(|k| (k == "KEYLOOM_HOME").then(|| home.path().to_path_buf()));
    let store = FileKeyStore::in_secrets(&paths);
    assert_eq!(store.path(), paths.secrets().join("sync-keyring.json"));
    assert_eq!(store.load().unwrap(), None);
    store.delete().unwrap(); // nothing to delete is fine

    let folder = make_temp_folder();
    let (k, _) = SyncPassword::connect(
        &FolderTransport::new(folder.path()),
        None,
        "correct horse battery",
        100_000,
    )
    .unwrap();
    store.save(&k).unwrap();
    let loaded = store.load().unwrap().unwrap();
    assert!(loaded == k && loaded.has_password());
    let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(store.path()), 0o600);
    assert_eq!(mode(&paths.secrets()), 0o700);

    // A second save replaces the file atomically; no temp files remain.
    store.save(&k.rotated()).unwrap();
    assert_eq!(std::fs::read_dir(paths.secrets()).unwrap().count(), 1);
    store.delete().unwrap();
    assert_eq!(store.load().unwrap(), None);
}

#[test]
fn file_store_refuses_links_and_garbage() {
    let dir = make_temp_folder();
    let outside = make_temp_folder();
    let path = dir.path().join("sync-keyring.json");
    let store = FileKeyStore::new(&path);
    std::fs::write(&path, "not json").unwrap();
    assert_eq!(
        store.load().unwrap_err(),
        SyncError::Malformed("stored keyring".into())
    );
    std::fs::remove_file(&path).unwrap();
    let target = outside.path().join("k");
    std::fs::write(
        &target,
        serde_json::to_vec(&SyncKeyring::generate()).unwrap(),
    )
    .unwrap();
    symlink(&target, &path).unwrap();
    assert!(matches!(store.load(), Err(SyncError::KeyStore(_))));
    // Saving replaces the link instead of writing through it.
    let k = SyncKeyring::generate();
    store.save(&k).unwrap();
    assert_eq!(store.load().unwrap(), Some(k));
    assert!(std::fs::symlink_metadata(&path).unwrap().is_file());
    assert_ne!(
        std::fs::read(&target).unwrap(),
        std::fs::read(&path).unwrap()
    );
}

#[test]
fn system_store_keeps_using_an_existing_secrets_file() {
    let home = make_temp_folder();
    let paths = Paths::from_env(|k| (k == "KEYLOOM_HOME").then(|| home.path().to_path_buf()));
    FileKeyStore::in_secrets(&paths)
        .save(&SyncKeyring::generate())
        .unwrap();
    let (store, backend) = system_key_store(&paths); // never contacts the Secret Service when the file exists
    assert_eq!(backend, KeyStoreBackend::File);
    assert!(store.load().unwrap().is_some());
}
