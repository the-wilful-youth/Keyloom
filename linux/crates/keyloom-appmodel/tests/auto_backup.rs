//! AutoBackup, CloudFolders and ShortcutSheet: ports of AutoBackupTests (the scheduler test is in tests/app.rs).

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Duration, Utc};
use keyloom_appmodel::auto_backup::{
    AutoBackup, BackupFrequency, CloudFolders, SheetRow, ShortcutSheet,
};
use keyloom_appmodel::data_services::ArchiveService;
use keyloom_core::Snippet;
use keyloom_storage::SnippetStore;
use tempfile::TempDir;

fn at(secs: i64) -> DateTime<Utc> {
    DateTime::from_timestamp(secs, 0).unwrap()
}

fn database() -> (TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("keyloom/keyloom.db");
    SnippetStore::open(&db)
        .unwrap()
        .insert(&Snippet::new("Sig", ";sig", "Best regards"))
        .unwrap();
    (dir, db)
}

fn listing(dir: &Path) -> HashSet<String> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect()
}

#[test]
fn file_names_sort_in_time_order() {
    let a = AutoBackup::file_name(at(1_000_000));
    let b = AutoBackup::file_name(at(1_000_001));
    assert!(a < b);
    assert!(a.starts_with("Keyloom auto-backup ") && a.ends_with(".sqlite3"));
}

#[test]
fn due_follows_frequency() {
    let now = Utc::now();
    assert!(!AutoBackup::is_due(None, now, BackupFrequency::Off));
    assert!(AutoBackup::is_due(None, now, BackupFrequency::Daily));
    assert!(!AutoBackup::is_due(
        Some(now - Duration::hours(1)),
        now,
        BackupFrequency::Daily
    ));
    assert!(AutoBackup::is_due(
        Some(now - Duration::hours(25)),
        now,
        BackupFrequency::Daily
    ));
    assert!(!AutoBackup::is_due(
        Some(now - Duration::days(3)),
        now,
        BackupFrequency::Weekly
    ));
    assert!(AutoBackup::is_due(
        Some(now + Duration::hours(1)),
        now,
        BackupFrequency::Weekly
    )); // clock moved back
}

#[test]
fn frequency_raw_values_round_trip() {
    for f in BackupFrequency::ALL {
        assert_eq!(BackupFrequency::from_raw(f.raw_value()), Some(f));
    }
    assert_eq!(BackupFrequency::Weekly.title(), "Weekly");
}

#[test]
fn prune_keeps_newest_and_ignores_other_files() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let names: Vec<String> = (1..=5)
        .map(|i| AutoBackup::file_name(at(i * 1000)))
        .collect();
    for n in &names {
        std::fs::write(dir.join(n), "x").unwrap();
    }
    let foreign = dir.join("my notes.sqlite3");
    std::fs::write(&foreign, "keep").unwrap();
    // A symlink with our name pattern is never followed or deleted.
    let link_name = AutoBackup::file_name(at(0));
    std::os::unix::fs::symlink(&foreign, dir.join(&link_name)).unwrap();

    let removed: HashSet<String> = AutoBackup::prune(dir, 2, None)
        .unwrap()
        .iter()
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(removed, names[..3].iter().cloned().collect());
    let mut expected: HashSet<String> = names[3..].iter().cloned().collect();
    expected.insert("my notes.sqlite3".into());
    expected.insert(link_name);
    assert_eq!(listing(dir), expected);
    let removed = AutoBackup::prune(dir, 0, None).unwrap(); // the newest is always kept
    assert_eq!(removed, [dir.join(&names[3])]);
    assert!(listing(dir).contains(&names[4]));
}

#[test]
fn run_writes_a_valid_backup_and_prunes() {
    let (_d, db) = database();
    let backups = tempfile::tempdir().unwrap();
    for i in 0..3 {
        AutoBackup::run(backups.path(), 2, at(2_000_000 + i), &db).unwrap();
    }
    let files = listing(backups.path());
    assert_eq!(files.len(), 2);
    for f in files {
        assert_eq!(
            ArchiveService::inspect_backup(&backups.path().join(f))
                .unwrap()
                .snippets,
            1
        );
    }
}

#[test]
fn run_after_the_clock_was_set_back_keeps_the_new_backup() {
    let (_d, db) = database();
    let backups = tempfile::tempdir().unwrap();
    for i in 1..=2 {
        std::fs::write(
            backups
                .path()
                .join(AutoBackup::file_name(at(3_000_000 + i))),
            "x",
        )
        .unwrap();
    }
    let new = AutoBackup::run(backups.path(), 2, at(1_000_000), &db).unwrap();
    let left = listing(backups.path());
    assert_eq!(left.len(), 2);
    assert!(left.contains(&new.file_name().unwrap().to_string_lossy().into_owned()));
}

#[test]
fn cloud_folders_find_the_desktop_sync_clients() {
    let home = tempfile::tempdir().unwrap();
    assert!(CloudFolders::available(home.path()).is_empty());
    for d in ["Dropbox", "Nextcloud"] {
        std::fs::create_dir_all(home.path().join(d)).unwrap();
    }
    std::fs::write(home.path().join("OneDrive"), "a file, not a folder").unwrap();
    let names: Vec<String> = CloudFolders::available(home.path())
        .into_iter()
        .map(|l| l.name)
        .collect();
    assert_eq!(names, ["Dropbox", "Nextcloud"]);
}

#[test]
fn shortcut_sheet_groups_enabled_snippets_by_folder() {
    let mut off = Snippet::new("Off", ";off", "x");
    off.enabled = false;
    let mut b = Snippet::new("Bee", ";b", "x");
    b.folder = Some("Work".into());
    let mut a = Snippet::new("Ay", ";a", "x");
    a.folder = Some("Work".into());
    let mut p = Snippet::new("Home", ";home", "x");
    p.folder = Some("Personal".into());
    let loose = Snippet::new(";loose", ";loose", "x"); // name equal to the shortcut: not repeated
    let groups = ShortcutSheet::groups(&[off, b, a, p, loose]);
    let folders: Vec<&str> = groups.iter().map(|g| g.folder.as_str()).collect();
    assert_eq!(folders, ["Personal", "Work", "Unfiled"]);
    let work: Vec<&str> = groups[1].rows.iter().map(|r| r.shortcut.as_str()).collect();
    assert_eq!(work, [";a", ";b"]);
    assert_eq!(
        groups[2].rows,
        [SheetRow {
            shortcut: ";loose".into(),
            name: String::new()
        }]
    );
}
