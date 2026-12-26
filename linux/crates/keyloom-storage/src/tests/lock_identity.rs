//! Port of `DatabaseLockIdentityTests.swift`.

use super::*;
use rustix::fs::{FlockOperation, Mode, OFlags};

fn temp_folder() -> PathBuf {
    let dir = temp_path("keyloom-lock", "Keyloom");
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Delete All renames the data folder away between another process's open() and flock(): the lock it then gets is on
/// an unreachable inode. The identity check must notice, and a new lock must land on the file now at the path.
#[test]
fn lock_on_a_file_renamed_away_is_not_treated_as_held() {
    let dir = temp_folder();
    let path = DatabaseMaintenanceLock::lock_path_for_folder(&dir);
    let stale = rustix::fs::open(
        &path,
        OFlags::RDWR | OFlags::CREATE | OFlags::CLOEXEC,
        Mode::from_raw_mode(0o600),
    )
    .unwrap();
    assert!(DatabaseMaintenanceLock::is_current(&stale, &path));
    std::fs::rename(&dir, dir.parent().unwrap().join(".Keyloom-deleting")).unwrap();
    rustix::fs::flock(&stale, FlockOperation::NonBlockingLockShared).unwrap(); // flock on the unlinked inode works
    assert!(!DatabaseMaintenanceLock::is_current(&stale, &path)); // but it is no longer the file at the path

    std::fs::create_dir_all(&dir).unwrap();
    let fresh =
        DatabaseMaintenanceLock::open_locked(&path, FlockOperation::NonBlockingLockExclusive)
            .unwrap();
    assert!(DatabaseMaintenanceLock::is_current(&fresh, &path));
    // The stale shared lock does not block the new file, which is why the check matters; a holder of the new file does.
    assert!(
        DatabaseMaintenanceLock::try_acquire_at(&path, LockMode::Shared, true)
            .unwrap()
            .is_none()
    );
    assert!(DatabaseMaintenanceLock::try_hold_agent_lock(&dir.join("agent.lock")).is_some());
}

/// The agent re-reads after a transient failure (a restore/repair holding the lock), not after a corrupt file.
#[test]
fn only_lock_and_busy_failures_are_transient() {
    assert!(StoreError::Conflict(DatabaseMaintenanceLock::BUSY_MESSAGE.into()).is_transient());
    assert!(
        StoreError::Sqlite {
            code: 5,
            message: "database is locked".into()
        }
        .is_transient()
    ); // SQLITE_BUSY
    assert!(
        StoreError::Sqlite {
            code: 6 | (1 << 8),
            message: "locked".into()
        }
        .is_transient()
    ); // LOCKED_SHAREDCACHE
    assert!(!StoreError::Corrupt("bad page".into()).is_transient());
    assert!(!StoreError::Conflict("duplicate shortcut".into()).is_transient());
    assert!(
        !StoreError::Sqlite {
            code: 11,
            message: "malformed".into()
        }
        .is_transient()
    ); // SQLITE_CORRUPT
    assert!(
        !StoreError::NewerSchema {
            found: 9,
            supported: 4
        }
        .is_transient()
    );
}

/// A process spawned while a lock is held shares its descriptor until the child's exec, so releasing must unlock,
/// not just close. Modelled deterministically with a dup of the same open file description.
#[test]
fn releasing_the_lock_unlocks_even_while_the_descriptor_is_shared() {
    let path = temp_path("keyloom-lock", DatabaseMaintenanceLock::FILE_NAME);
    let held = DatabaseMaintenanceLock::try_acquire_at(&path, LockMode::Exclusive, true)
        .unwrap()
        .unwrap();
    let shared = rustix::io::dup(held.raw_fd().unwrap()).unwrap(); // what a concurrently spawned child holds
    drop(held);
    assert!(
        DatabaseMaintenanceLock::try_acquire_at(&path, LockMode::Shared, true)
            .unwrap()
            .is_some()
    );
    drop(shared);
}

/// In-process grant: while this process holds the folder exclusively (maintenance), its own read-write stores still
/// open; another process (bypassing the registry) is refused, and `SnippetStore::open` reports the busy message.
#[test]
fn exclusive_holder_grants_its_own_process_and_refuses_others() {
    let db = temp_db();
    drop(open(&db));
    let exclusive = DatabaseMaintenanceLock::try_acquire_for_database(&db, LockMode::Exclusive)
        .unwrap()
        .unwrap();
    open(&db).insert(&snip("/inside")).unwrap();
    let lock = DatabaseMaintenanceLock::lock_path_for_database(&db);
    assert!(
        DatabaseMaintenanceLock::try_acquire_at(&lock, LockMode::Shared, true)
            .unwrap()
            .is_none()
    );
    drop(exclusive);
    let shared = DatabaseMaintenanceLock::try_acquire_at(&lock, LockMode::Shared, true)
        .unwrap()
        .unwrap();
    assert!(
        DatabaseMaintenanceLock::try_acquire_for_database(&db, LockMode::Exclusive)
            .unwrap()
            .is_none()
    );
    drop(shared);
    let other = DatabaseMaintenanceLock::try_acquire_at(&lock, LockMode::Exclusive, true)
        .unwrap()
        .unwrap();
    let refused = SnippetStore::open(&db).err().unwrap();
    assert_eq!(
        refused,
        StoreError::Conflict(DatabaseMaintenanceLock::BUSY_MESSAGE.into())
    );
    assert!(refused.is_transient());
    drop(other);
}
