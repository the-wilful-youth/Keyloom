//! Port of FolderTransportHostileFileTests.swift (threat model D-SY-9: files in the sync folder are hostile; no
//! symlinks, regular files only, size caps). `hostilePeerFileBecomesAnIssueAndSyncCarriesOn` drives the engine and
//! arrives with it. Also: inotify watching (Linux), which macOS tests through the engine.

use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::support::{device_dir, make_temp_folder};
use crate::*;

fn manifest_url(folder: &Path, id: &str) -> PathBuf {
    device_dir(folder, id).join("manifest.klsm")
}

fn make_device_dir(folder: &Path, id: &str) {
    std::fs::create_dir_all(device_dir(folder, id).join("bundles")).unwrap();
}

/// A target outside the sync folder that a planted link points at.
fn outside_file(dir: &Path) -> PathBuf {
    let url = dir.join("target");
    std::fs::write(&url, "secret").unwrap();
    url
}

fn is_transport_error<T: std::fmt::Debug>(r: Result<T, SyncError>) -> bool {
    matches!(r, Err(SyncError::Transport(why)) if !why.is_empty())
}

fn mkfifo(path: &Path) {
    rustix::fs::mknodat(
        rustix::fs::CWD,
        path,
        rustix::fs::FileType::Fifo,
        rustix::fs::Mode::from_raw_mode(0o600),
        0,
    )
    .unwrap();
}

#[test]
fn normal_files_still_round_trip() {
    let folder = make_temp_folder();
    let t = FolderTransport::new(folder.path());
    assert_eq!(t.read_manifest("A").unwrap(), None);
    t.write_manifest(b"m", "A").unwrap();
    t.write_bundle(b"b", "A", 7).unwrap();
    assert_eq!(t.read_manifest("A").unwrap().as_deref(), Some(&b"m"[..]));
    assert_eq!(t.read_bundle("A", 7).unwrap().as_deref(), Some(&b"b"[..]));
    assert_eq!(t.read_bundle("A", 8).unwrap(), None);
    assert_eq!(t.device_ids().unwrap(), vec!["A".to_string()]);
    assert_eq!(t.bundle_sequences("A").unwrap(), vec![7]);
    // No temp files left behind.
    let names: Vec<_> = std::fs::read_dir(device_dir(folder.path(), "A"))
        .unwrap()
        .collect();
    assert_eq!(names.len(), 2);
    assert_eq!(
        t.read_manifest("../x").unwrap_err(),
        SyncError::InvalidDeviceId("../x".into())
    );
}

#[test]
fn symlinked_manifest_and_bundle_are_refused_not_followed() {
    let folder = make_temp_folder();
    let other = make_temp_folder();
    make_device_dir(folder.path(), "B");
    let target = outside_file(other.path());
    symlink(&target, manifest_url(folder.path(), "B")).unwrap();
    symlink(
        &target,
        device_dir(folder.path(), "B").join("bundles/1.klsb"),
    )
    .unwrap();
    let t = FolderTransport::new(folder.path());
    assert!(is_transport_error(t.read_manifest("B")));
    assert!(is_transport_error(t.read_bundle("B", 1)));

    // A link to an unbounded device must be refused before any read.
    std::fs::remove_file(manifest_url(folder.path(), "B")).unwrap();
    symlink("/dev/zero", manifest_url(folder.path(), "B")).unwrap();
    assert!(is_transport_error(t.read_manifest("B")));
}

#[test]
fn fifo_is_refused_without_blocking() {
    let folder = make_temp_folder();
    make_device_dir(folder.path(), "B");
    mkfifo(&manifest_url(folder.path(), "B"));
    let start = Instant::now();
    assert!(is_transport_error(
        FolderTransport::new(folder.path()).read_manifest("B")
    ));
    assert!(start.elapsed() < Duration::from_secs(5));
}

#[test]
fn oversized_regular_file_is_refused() {
    let folder = make_temp_folder();
    make_device_dir(folder.path(), "B");
    std::fs::write(manifest_url(folder.path(), "B"), [0u8; 65]).unwrap();
    let t = FolderTransport::with_max_file_bytes(folder.path(), 64);
    assert_eq!(t.read_manifest("B").unwrap_err(), SyncError::Oversize);
    std::fs::write(manifest_url(folder.path(), "B"), [0u8; 64]).unwrap();
    assert_eq!(t.read_manifest("B").unwrap().map(|d| d.len()), Some(64));
}

#[test]
fn symlinked_device_folder_is_not_a_device_and_is_never_written_through() {
    let folder = make_temp_folder();
    let outside = make_temp_folder();
    std::fs::write(outside.path().join("manifest.klsm"), "outside").unwrap();
    let devices = folder.path().join("keyloom-sync/v1/devices");
    std::fs::create_dir_all(&devices).unwrap();
    symlink(outside.path(), devices.join("B")).unwrap();
    let t = FolderTransport::new(folder.path());

    assert!(t.device_ids().unwrap().is_empty());
    assert!(t.bundle_sequences("B").unwrap().is_empty());
    assert!(is_transport_error(t.read_manifest("B")));
    assert!(is_transport_error(t.write_manifest(b"evil", "B")));
    assert!(is_transport_error(t.write_bundle(b"evil", "B", 1)));
    let left: Vec<_> = std::fs::read_dir(outside.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(left, vec!["manifest.klsm".to_string()]);
    assert_eq!(
        std::fs::read(outside.path().join("manifest.klsm")).unwrap(),
        b"outside"
    );
}

#[test]
fn symlinked_sync_tree_is_refused_for_writes_and_watching() {
    let folder = make_temp_folder();
    let outside = make_temp_folder();
    symlink(outside.path(), folder.path().join("keyloom-sync")).unwrap();
    let t = FolderTransport::new(folder.path());
    assert!(is_transport_error(t.write_manifest(b"evil", "A")));
    assert!(is_transport_error(t.start_watching(Box::new(|| {}))));
    t.stop_watching();
    assert_eq!(std::fs::read_dir(outside.path()).unwrap().count(), 0);
}

#[test]
fn the_chosen_folder_itself_may_be_a_link() {
    let real = make_temp_folder();
    let links = make_temp_folder();
    let link = links.path().join("sync");
    symlink(real.path(), &link).unwrap();
    let t = FolderTransport::new(&link);
    t.write_manifest(b"m", "A").unwrap();
    assert_eq!(t.read_manifest("A").unwrap().as_deref(), Some(&b"m"[..]));
    assert!(
        real.path()
            .join("keyloom-sync/v1/devices/A/manifest.klsm")
            .exists()
    );
}

/// Port of SyncEngineTests.folderWatcherFiresOnPeerWrites, writing the peer's files directly instead of through an
/// engine run: events for new device folders and for files in their (re-armed) bundles folder, none after stopping.
#[cfg(target_os = "linux")]
#[test]
fn folder_watcher_fires_on_peer_writes() {
    use std::sync::mpsc;

    let folder = make_temp_folder();
    let a = FolderTransport::new(folder.path());
    let b = FolderTransport::new(folder.path());
    let (tx, rx) = mpsc::channel();
    let tx = std::sync::Mutex::new(tx);
    a.start_watching(Box::new(move || {
        let _ = tx.lock().unwrap().send(());
    }))
    .unwrap();
    let drain = |gap: u64| while rx.recv_timeout(Duration::from_millis(gap)).is_ok() {};

    b.write_bundle(b"1", "B", 1).unwrap(); // creates B's folder and bundle
    b.write_manifest(b"m", "B").unwrap();
    assert!(rx.recv_timeout(Duration::from_secs(5)).is_ok());
    drain(500);

    b.write_bundle(b"2", "B", 2).unwrap(); // into B/bundles, watched after the re-arm
    assert!(rx.recv_timeout(Duration::from_secs(5)).is_ok());
    a.stop_watching();
    drain(300);
    b.write_bundle(b"3", "B", 3).unwrap();
    assert!(rx.recv_timeout(Duration::from_secs(1)).is_err());
}

#[cfg(target_os = "linux")]
#[test]
fn watcher_can_stop_itself_from_its_handler_and_restart() {
    use std::sync::{Arc, mpsc};

    let folder = make_temp_folder();
    let t = Arc::new(FolderTransport::new(folder.path()));
    let (tx, rx) = mpsc::channel();
    let tx = std::sync::Mutex::new(tx);
    let weak = Arc::downgrade(&t);
    t.start_watching(Box::new(move || {
        if let Some(t) = weak.upgrade() {
            t.stop_watching(); // must not deadlock
        }
        let _ = tx.lock().unwrap().send(());
    }))
    .unwrap();
    FolderTransport::new(folder.path())
        .write_manifest(b"m", "B")
        .unwrap();
    assert!(rx.recv_timeout(Duration::from_secs(5)).is_ok());
    // Restart replaces the old watcher cleanly.
    t.start_watching(Box::new(|| {})).unwrap();
    t.start_watching(Box::new(|| {})).unwrap();
    t.stop_watching();
}
