//! Ports of `macos/Tests/KeyloomStorageTests`, one module per Swift file. Temp directories only; nothing touches the
//! user's data, the Secret Service or input devices.

mod data_integrity;
mod linux;
mod lock_identity;
mod read_only;
mod released_schema;
mod safe_restore;
mod sensitive_backup;
mod snippet_store;
mod storage_v3;
mod test_isolation;

use crate::*;
use keyloom_core::{Snippet, Trigger};
use rusqlite::Connection;
use std::path::{Path, PathBuf};

/// A fresh, not yet existing directory under the temp dir, with `name` inside it.
pub(crate) fn temp_path(prefix: &str, name: &str) -> PathBuf {
    std::env::temp_dir()
        .join(format!("{prefix}-{}", uuid::Uuid::new_v4()))
        .join(name)
}

pub(crate) fn temp_db() -> PathBuf {
    temp_path("keyloom-tests", "keyloom.sqlite3")
}

pub(crate) fn temp_dir() -> PathBuf {
    let d = std::env::temp_dir().join(format!("keyloom-tests-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

pub(crate) fn snip(shortcut: &str) -> Snippet {
    snip_c(shortcut, "body")
}

pub(crate) fn snip_c(shortcut: &str, content: &str) -> Snippet {
    Snippet::new(format!("n {shortcut}"), shortcut, content)
}

pub(crate) fn snip_t(shortcut: &str, trigger: Trigger) -> Snippet {
    let mut s = snip(shortcut);
    s.trigger = trigger;
    s
}

pub(crate) fn snippet(name: &str, shortcut: &str, content: &str) -> Snippet {
    Snippet::new(name, shortcut, content)
}

pub(crate) fn open(path: &Path) -> SnippetStore {
    SnippetStore::open(path).unwrap()
}

/// A plain SQLite connection, as the Swift tests use `sqlite3_open`.
pub(crate) fn raw(path: &Path) -> Connection {
    Connection::open(path).unwrap()
}

pub(crate) fn sql(path: &Path, statements: &str) {
    raw(path).execute_batch(statements).unwrap();
}

pub(crate) fn scalar(path: &Path, sql: &str) -> Option<i64> {
    let c = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
    c.query_row(sql, [], |r| r.get::<_, i64>(0)).ok()
}

pub(crate) fn integrity_ok(path: &Path) -> bool {
    let Ok(c) = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
    else {
        return false;
    };
    c.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))
        .is_ok_and(|s| s == "ok")
}

pub(crate) fn mode_of(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).unwrap().permissions().mode() & 0o7777
}

pub(crate) fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

pub(crate) fn file_contains(path: &Path, text: &str) -> bool {
    contains(&std::fs::read(path).unwrap(), text.as_bytes())
}

pub(crate) fn names_in(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

pub(crate) fn set(items: &[&str]) -> std::collections::HashSet<String> {
    items.iter().map(|s| s.to_string()).collect()
}

/// Builds an old-version database by running the real migration SQL of that version, then `extra`.
pub(crate) fn old_database(version: usize, extra: &str) -> PathBuf {
    let url = temp_db();
    std::fs::create_dir_all(url.parent().unwrap()).unwrap();
    let db = raw(&url);
    for m in &crate::migrations::MIGRATIONS[..version] {
        db.execute_batch(m).unwrap();
    }
    db.execute_batch(&format!("{extra}; PRAGMA user_version = {version};"))
        .unwrap();
    url
}

pub(crate) fn is_conflict(r: &SyncApplyResult) -> bool {
    matches!(r, SyncApplyResult::Conflict(_))
}
