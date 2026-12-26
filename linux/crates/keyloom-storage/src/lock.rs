//! Cross-process coordination for database maintenance (restore, repair, Delete All): port of
//! `DatabaseMaintenanceLock.swift`. One advisory `flock` file per data folder:
//! - maintenance takes it exclusively;
//! - cooperating writers (the CLI, the app's library, template, exclusion and sync writes) take it shared.
//!
//! Neither side waits: whoever finds the lock taken refuses with a message, so nothing blocks or polls. The kernel
//! releases a lock when its process exits, so a crash can't leave a stale lock.
//!
//! Every read-write `SnippetStore` holds the shared lock for the connection's whole lifetime. The lock file must
//! never be unlinked while it is held; restore and repair replace only the database file, Delete All renames the whole
//! folder away first.

use crate::error::{Result, StoreError};
use crate::owner_only::create_private_dirs;
use rustix::fs::{FlockOperation, Mode, OFlags};
use std::collections::HashMap;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockMode {
    Shared,
    Exclusive,
}

/// Folders this process holds exclusively: its own writes during its maintenance are coordinated in-process, so a
/// shared request from this process is granted without a second `flock`.
fn registry() -> &'static Mutex<HashMap<PathBuf, usize>> {
    static R: OnceLock<Mutex<HashMap<PathBuf, usize>>> = OnceLock::new();
    R.get_or_init(|| Mutex::new(HashMap::new()))
}

#[derive(Debug)]
pub struct DatabaseMaintenanceLock {
    fd: Option<OwnedFd>,
    folder: Option<PathBuf>,
}

impl Drop for DatabaseMaintenanceLock {
    fn drop(&mut self) {
        // Unlock before closing: a process spawned meanwhile shares the open file until its exec, so close alone can
        // keep the lock.
        if let Some(fd) = self.fd.take() {
            let _ = rustix::fs::flock(&fd, FlockOperation::Unlock);
            drop(fd);
        }
        if let Some(folder) = self.folder.take() {
            let mut r = registry().lock().unwrap_or_else(|e| e.into_inner());
            if let Some(n) = r.get_mut(&folder) {
                *n = n.saturating_sub(1);
                if *n == 0 {
                    r.remove(&folder);
                }
            }
        }
    }
}

impl DatabaseMaintenanceLock {
    pub const FILE_NAME: &'static str = "data-maintenance.lock";
    pub const BUSY_MESSAGE: &'static str = "Another Keyloom process is replacing or repairing the database. Try again when it has finished.";

    /// The expansion agent's single-instance lock, always next to the real data (Linux: the real data directory,
    /// `$XDG_DATA_HOME/keyloom/agent.lock`, ignoring `KEYLOOM_HOME` like the macOS path ignores `KEYLOOM_DB`).
    pub fn agent_lock_path() -> PathBuf {
        crate::isolation::TestIsolation::support_directory().join("agent.lock")
    }

    pub fn lock_path_for_database(store: &Path) -> PathBuf {
        Self::lock_path_for_folder(store.parent().unwrap_or(Path::new("/")))
    }

    pub fn lock_path_for_folder(folder: &Path) -> PathBuf {
        crate::paths::standardize(folder).join(Self::FILE_NAME)
    }

    /// Takes the lock for the database at `store` without waiting; None if another process holds it in a conflicting
    /// mode. Errs when the lock file can't be opened: callers treat that as "not coordinated" and refuse (fail closed).
    pub fn try_acquire_for_database(store: &Path, mode: LockMode) -> Result<Option<Self>> {
        Self::try_acquire_at(&Self::lock_path_for_database(store), mode, false)
    }

    pub fn try_acquire_for_folder(folder: &Path, mode: LockMode) -> Result<Option<Self>> {
        Self::try_acquire_at(&Self::lock_path_for_folder(folder), mode, false)
    }

    /// `bypassing_registry`: tests only, to act as another process (its own descriptor, no in-process grant).
    pub(crate) fn try_acquire_at(
        path: &Path,
        mode: LockMode,
        bypassing_registry: bool,
    ) -> Result<Option<Self>> {
        let parent = path.parent().unwrap_or(Path::new("/"));
        let _ = create_private_dirs(parent);
        // The real path, so any symlinked spelling names the same folder in the registry.
        let folder = std::fs::canonicalize(parent).map_err(|e| {
            StoreError::Invalid(format!(
                "cannot resolve {}: errno {}",
                parent.display(),
                e.raw_os_error().unwrap_or(0)
            ))
        })?;
        if mode == LockMode::Shared && !bypassing_registry {
            let r = registry().lock().unwrap_or_else(|e| e.into_inner());
            if r.contains_key(&folder) {
                return Ok(Some(DatabaseMaintenanceLock {
                    fd: None,
                    folder: None,
                }));
            }
        }
        let op = if mode == LockMode::Exclusive {
            FlockOperation::NonBlockingLockExclusive
        } else {
            FlockOperation::NonBlockingLockShared
        };
        let fd = match Self::open_locked(path, op) {
            Ok(fd) => fd,
            Err(e) if e == rustix::io::Errno::WOULDBLOCK => return Ok(None),
            Err(e) => {
                return Err(StoreError::Invalid(format!(
                    "cannot open or lock {}: errno {}",
                    path.display(),
                    e.raw_os_error()
                )));
            }
        };
        if mode != LockMode::Exclusive || bypassing_registry {
            return Ok(Some(DatabaseMaintenanceLock {
                fd: Some(fd),
                folder: None,
            }));
        }
        *registry()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(folder.clone())
            .or_insert(0) += 1;
        Ok(Some(DatabaseMaintenanceLock {
            fd: Some(fd),
            folder: Some(folder),
        }))
    }

    /// Non-blocking `flock` on the agent's single-instance lock. Holding it proves that no agent process is alive:
    /// every agent takes it before anything else and keeps it for life. None: an agent still holds it.
    pub fn try_hold_agent_lock(path: &Path) -> Option<Self> {
        if let Some(parent) = path.parent() {
            let _ = create_private_dirs(parent);
        }
        Self::open_locked(path, FlockOperation::NonBlockingLockExclusive)
            .ok()
            .map(|fd| DatabaseMaintenanceLock {
                fd: Some(fd),
                folder: None,
            })
    }

    /// Non-blocking open + `flock`, then checks that the locked file is still the one at `path`: if Delete All renamed
    /// or removed it between the two calls, the lock would be on an unreachable inode that no other process can see.
    /// Retries once on a mismatch, then reports EWOULDBLOCK (busy).
    pub(crate) fn open_locked(
        path: &Path,
        op: FlockOperation,
    ) -> std::result::Result<OwnedFd, rustix::io::Errno> {
        for _ in 0..2 {
            let fd = rustix::fs::open(
                path,
                OFlags::RDWR | OFlags::CREATE | OFlags::CLOEXEC | OFlags::NOFOLLOW,
                Mode::from_raw_mode(0o600),
            )?;
            rustix::fs::flock(&fd, op)?;
            if Self::is_current(&fd, path) {
                return Ok(fd);
            }
        }
        Err(rustix::io::Errno::WOULDBLOCK)
    }

    /// True if `fd` is the file now at `path` (same device and inode; the lock file itself is never a symlink).
    #[allow(clippy::unnecessary_cast)] // st_dev/st_ino widths differ between Linux and macOS
    pub(crate) fn is_current(fd: impl AsFd, path: &Path) -> bool {
        match (rustix::fs::fstat(fd), std::fs::symlink_metadata(path)) {
            (Ok(held), Ok(named)) => {
                held.st_dev as u64 == named.dev() && held.st_ino as u64 == named.ino()
            }
            _ => false,
        }
    }

    #[cfg(test)]
    pub(crate) fn raw_fd(&self) -> Option<std::os::fd::BorrowedFd<'_>> {
        self.fd.as_ref().map(|f| f.as_fd())
    }
}
