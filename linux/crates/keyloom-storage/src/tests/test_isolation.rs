//! Port of `TestIsolationTests.swift`: fail-closed test-database isolation. Temp "data directories" only, each test
//! with a fresh latch (never the process-wide one).

use super::*;
use crate::paths::{resolve_symlinks, standardize};
use std::collections::HashMap;
use std::os::unix::fs::symlink;

struct Fixture {
    home: PathBuf,
    support: PathBuf,
    latch: Latch,
}

impl Fixture {
    fn new() -> Self {
        let home = std::env::temp_dir().join(format!("iso-{}", uuid::Uuid::new_v4()));
        let support = home.join(".local/share/keyloom");
        std::fs::create_dir_all(&support).unwrap();
        Fixture {
            home,
            support,
            latch: Latch::new(),
        }
    }

    fn resolve(&self, env: &[(&str, &str)]) -> Resolution {
        let env: HashMap<String, String> = env
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        TestIsolation::resolve_in(&self.support, &|k| env.get(k).cloned(), &self.latch)
    }

    fn marker(&self) -> PathBuf {
        TestIsolation::marker_path(&self.support)
    }

    fn mark(&self, text: &str) {
        let _ = std::fs::remove_file(self.marker());
        std::fs::write(self.marker(), text).unwrap();
    }

    fn test_db(&self) -> PathBuf {
        let url = self.home.join("test/keyloom.sqlite3");
        std::fs::create_dir_all(url.parent().unwrap()).unwrap();
        std::fs::write(&url, b"").unwrap();
        url
    }
}

fn canonical(p: &Path) -> PathBuf {
    standardize(&resolve_symlinks(p))
}

#[test]
fn no_marker_means_normal_behaviour() {
    assert_eq!(Fixture::new().resolve(&[]), Ok(None));
}

#[test]
fn valid_marker_selects_the_test_database_without_environment() {
    let f = Fixture::new();
    let db = f.test_db();
    f.mark(&format!("{}\n", db.display()));
    assert_eq!(f.resolve(&[]), Ok(Some(canonical(&db))));
}

#[test]
fn symlinked_or_special_marker_refuses_instead_of_falling_back_to_the_real_database() {
    let f = Fixture::new();
    // Dangling symlink: must refuse (fail closed), not read as "no marker".
    symlink(f.home.join("nowhere"), f.marker()).unwrap();
    assert!(f.resolve(&[]).is_err(), "dangling marker link must refuse");
    std::fs::remove_file(f.marker()).unwrap();
    // Symlink to a valid marker text elsewhere: still refused, only a regular file counts.
    let db = f.test_db();
    let text = f.home.join("marker-text");
    std::fs::write(&text, format!("{}\n", db.display())).unwrap();
    symlink(&text, f.marker()).unwrap();
    let refusal = f.resolve(&[]).unwrap_err();
    assert!(refusal.message.contains("regular file"));
    std::fs::remove_file(f.marker()).unwrap();
    // A directory (or FIFO) in the marker's place is not read.
    std::fs::create_dir(f.marker()).unwrap();
    assert!(f.resolve(&[]).is_err(), "directory marker must refuse");
}

#[test]
fn missing_test_database_refuses() {
    let f = Fixture::new();
    f.mark(&f.home.join("gone/keyloom.sqlite3").display().to_string());
    assert!(f.resolve(&[]).is_err());
}

#[test]
fn relative_empty_or_real_path_refuses() {
    let f = Fixture::new();
    for text in [
        "".to_string(),
        "relative/keyloom.sqlite3".into(),
        f.support.join("keyloom.sqlite3").display().to_string(),
    ] {
        f.mark(&text);
        assert!(f.resolve(&[]).is_err(), "must refuse {text}");
    }
}

#[test]
fn production_directory_aliases_are_refused() {
    let f = Fixture::new();
    std::fs::write(f.support.join("keyloom.sqlite3"), b"").unwrap();
    let alias = f.home.join("symlink-to-support");
    symlink(&f.support, &alias).unwrap();
    // A differently cased spelling is refused too (compared case-insensitively, as on macOS: fail closed).
    for path in [
        alias.join("keyloom.sqlite3"),
        f.support.parent().unwrap().join("KEYLOOM/keyloom.sqlite3"),
    ] {
        f.mark(&path.display().to_string());
        let refusal = f.resolve(&[]).unwrap_err();
        assert!(
            refusal.message.contains("real data folder"),
            "{path:?}: {}",
            refusal.message
        );
    }
}

#[test]
fn latches_canonical_parent_and_refuses_retargeted_alias() {
    let f = Fixture::new();
    let first = f.test_db();
    let other = f.home.join("other");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join(first.file_name().unwrap()), b"").unwrap();
    let alias = f.home.join("alias");
    symlink(first.parent().unwrap(), &alias).unwrap();
    f.mark(&alias.join(first.file_name().unwrap()).display().to_string());
    assert_eq!(f.resolve(&[]), Ok(Some(canonical(&first))));
    std::fs::remove_file(&alias).unwrap();
    symlink(&other, &alias).unwrap();
    assert!(
        f.resolve(&[]).is_err(),
        "must refuse after retargeting the parent"
    );
}

#[test]
fn hard_linked_database_is_refused() {
    let f = Fixture::new();
    let db = f.test_db();
    let alias = f.home.join("hardlink.sqlite3");
    std::fs::hard_link(&db, &alias).unwrap();
    f.mark(&alias.display().to_string());
    assert!(
        f.resolve(&[])
            .unwrap_err()
            .message
            .contains("separate copy")
    );
}

#[test]
fn conflicting_environment_refuses_matching_is_accepted() {
    let f = Fixture::new();
    let db = f.test_db();
    f.mark(&db.display().to_string());
    assert!(f.resolve(&[("KEYLOOM_DB", "/tmp/other.sqlite3")]).is_err());
    assert_eq!(
        f.resolve(&[("KEYLOOM_DB", &db.display().to_string())]),
        Ok(Some(canonical(&db)))
    );
}

// Latch: a process bound to a test database never switches.

#[test]
fn latch_never_bound_stays_unchanged() {
    let f = Fixture::new();
    for _ in 0..3 {
        assert_eq!(f.resolve(&[]), Ok(None));
    }
    f.mark("relative"); // a refusal doesn't bind either
    assert!(f.resolve(&[]).is_err());
    std::fs::remove_file(f.marker()).unwrap();
    assert_eq!(f.resolve(&[]), Ok(None));
}

#[test]
fn latch_refuses_when_the_marker_disappears() {
    let f = Fixture::new();
    let db = f.test_db();
    f.mark(&db.display().to_string());
    assert_eq!(f.resolve(&[]), Ok(Some(canonical(&db))));
    std::fs::remove_file(f.marker()).unwrap();
    assert!(
        f.resolve(&[]).is_err(),
        "must refuse, not fall back to the real database"
    );
    assert!(
        f.resolve(&[("KEYLOOM_DB", "/tmp/other.sqlite3")]).is_err(),
        "KEYLOOM_DB must not unbind"
    );
    f.mark(&db.display().to_string()); // the same marker again is accepted
    assert_eq!(f.resolve(&[]), Ok(Some(canonical(&db))));
}

#[test]
fn latch_refuses_another_test_database() {
    let f = Fixture::new();
    let db = f.test_db();
    f.mark(&db.display().to_string());
    assert_eq!(f.resolve(&[]), Ok(Some(canonical(&db))));
    let other = f.home.join("test/other.sqlite3");
    std::fs::write(&other, b"").unwrap();
    f.mark(&other.display().to_string());
    assert!(
        f.resolve(&[]).is_err(),
        "must refuse a different test database"
    );
}

#[test]
fn is_active_follows_the_marker_and_the_latch() {
    let f = Fixture::new();
    let none = |_: &str| None;
    assert!(!TestIsolation::is_active_in(&f.support, &none, &f.latch));
    f.mark("relative");
    assert!(TestIsolation::is_active_in(&f.support, &none, &f.latch)); // refused: fail closed
    let db = f.test_db();
    f.mark(&db.display().to_string());
    assert!(TestIsolation::is_active_in(&f.support, &none, &f.latch));
    std::fs::remove_file(f.marker()).unwrap();
    assert!(TestIsolation::is_active_in(&f.support, &none, &f.latch)); // bound
    assert_eq!(TestIsolation::EXIT_CODE, 78);
}
