//! Port of GoogleDriveTransportTests.swift against an in-memory appDataFolder.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use keyloom_sync::{SyncError, SyncKeyFileStorage, SyncLimits, SyncTransport};
use serde_json::json;

use super::fake::*;
use crate::*;

#[derive(Clone)]
struct File {
    id: String,
    name: String,
    data: Vec<u8>,
    modified: usize,
}

#[derive(Default)]
struct DriveState {
    files: Vec<File>,
    page_size: usize,
    change_batches: Vec<Vec<String>>,
    location_host: String,
    sessions: HashMap<String, (Option<String>, Option<String>)>,
    clock: usize,
}

/// In-memory appDataFolder answering the list, media, resumable-upload and changes calls the transport makes.
#[derive(Clone)]
struct FakeDrive(Arc<Mutex<DriveState>>);

impl FakeDrive {
    fn new() -> Self {
        FakeDrive(Arc::new(Mutex::new(DriveState {
            page_size: 2, // small, so listings page
            location_host: "www.googleapis.com".into(),
            ..DriveState::default()
        })))
    }

    fn state(&self) -> std::sync::MutexGuard<'_, DriveState> {
        self.0.lock().unwrap()
    }

    fn add(&self, name: &str, data: &[u8]) {
        let mut s = self.state();
        s.clock += 1;
        let file = File {
            id: format!("f{}", s.files.len() + 1),
            name: name.into(),
            data: data.to_vec(),
            modified: s.clock,
        };
        s.files.push(file);
    }

    fn names(&self) -> Vec<String> {
        let mut v: Vec<String> = self.state().files.iter().map(|f| f.name.clone()).collect();
        v.sort();
        v
    }

    fn session(s: &mut DriveState, file_id: Option<String>, name: Option<String>) -> Reply {
        let token = format!("u{}", s.sessions.len() + s.clock);
        s.sessions.insert(token.clone(), (file_id, name));
        Reply {
            status: 200,
            body: Vec::new(),
            headers: vec![(
                "Location".into(),
                format!(
                    "https://{}/upload/drive/v3/files?uploadType=resumable&upload_id={token}",
                    s.location_host
                ),
            )],
        }
    }

    fn handle(&self, req: &HttpRequest) -> Reply {
        let mut s = self.state();
        let q = query(&req.url);
        let p = path(&req.url);
        match (req.method.as_str(), p.as_str()) {
            ("GET", "/drive/v3/files") => {
                let start: usize = q.get("pageToken").map_or(0, |t| t.parse().unwrap());
                let end = (start + s.page_size).min(s.files.len());
                let files: Vec<_> = s.files[start..end]
                    .iter()
                    .map(|f| {
                        json!({"id": f.id, "name": f.name,
                               "modifiedTime": format!("2026-12-25T00:{:02}:00.000Z", f.modified)})
                    })
                    .collect();
                let mut body = json!({ "files": files });
                if end < s.files.len() {
                    body["nextPageToken"] = json!(end.to_string());
                }
                Reply::json(body)
            }
            ("GET", "/drive/v3/changes/startPageToken") => {
                Reply::json(json!({"startPageToken": "t0"}))
            }
            ("GET", "/drive/v3/changes") => {
                let batch = if s.change_batches.is_empty() {
                    Vec::new()
                } else {
                    s.change_batches.remove(0)
                };
                let changes: Vec<_> = batch.iter().map(|id| json!({ "fileId": id })).collect();
                Reply::json(
                    json!({"changes": changes, "newStartPageToken": format!("t{}", s.clock)}),
                )
            }
            ("GET", p) if p.starts_with("/drive/v3/files/") => {
                let id = p.rsplit('/').next().unwrap();
                match s.files.iter().find(|f| f.id == id) {
                    Some(f) => Reply::body(f.data.clone()),
                    None => Reply::status(404),
                }
            }
            ("POST", "/upload/drive/v3/files") => {
                let meta: serde_json::Value = serde_json::from_slice(&req.body).unwrap();
                assert_eq!(meta["parents"], json!(["appDataFolder"]));
                let name = meta["name"].as_str().map(str::to_string);
                Self::session(&mut s, None, name)
            }
            ("PATCH", p) if p.starts_with("/upload/drive/v3/files/") => {
                let id = p.rsplit('/').next().unwrap().to_string();
                if s.files.iter().any(|f| f.id == id) {
                    Self::session(&mut s, Some(id), None)
                } else {
                    Reply::status(404)
                }
            }
            ("PUT", "/upload/drive/v3/files") => {
                let Some((file_id, name)) = s
                    .sessions
                    .remove(q.get("upload_id").map_or("", String::as_str))
                else {
                    return Reply::status(404);
                };
                s.clock += 1;
                let clock = s.clock;
                if let Some(id) = file_id {
                    if let Some(f) = s.files.iter_mut().find(|f| f.id == id) {
                        f.data = req.body.clone();
                        f.modified = clock;
                        return Reply::json(json!({ "id": id }));
                    }
                }
                let id = format!("f{}", s.files.len() + 1);
                s.files.push(File {
                    id: id.clone(),
                    name: name.unwrap(),
                    data: req.body.clone(),
                    modified: clock,
                });
                Reply::json(json!({ "id": id }))
            }
            _ => Reply::status(500),
        }
    }
}

fn make_drive(max_file_bytes: usize) -> (GoogleDriveTransport, FakeDrive, Arc<FakeHttp>) {
    let drive = FakeDrive::new();
    let d = drive.clone();
    let http = FakeHttp::new(move |r| d.handle(r));
    let t = GoogleDriveTransport::with_options(
        fake_authorized(&http, google()),
        Duration::from_secs(3600),
        max_file_bytes,
    );
    (t, drive, http)
}

fn default_drive() -> (GoogleDriveTransport, FakeDrive, Arc<FakeHttp>) {
    make_drive(SyncLimits::default().max_envelope_bytes)
}

#[test]
fn drive_write_then_read_round_trips_manifest_and_bundle() {
    let (t, drive, http) = default_drive();
    t.write_manifest(b"manifest", "mac-A").unwrap();
    t.write_bundle(b"bundle", "mac-A", 7).unwrap();
    assert_eq!(
        drive.names(),
        [
            "devices.mac-A.bundles.7.klsb",
            "devices.mac-A.manifest.klsm"
        ]
    );
    assert_eq!(
        t.read_manifest("mac-A").unwrap().as_deref(),
        Some(&b"manifest"[..])
    );
    assert_eq!(
        t.read_bundle("mac-A", 7).unwrap().as_deref(),
        Some(&b"bundle"[..])
    );
    assert_eq!(t.read_bundle("mac-A", 8).unwrap(), None);
    assert_eq!(t.read_manifest("mac-B").unwrap(), None);
    assert_eq!(t.device_ids().unwrap(), ["mac-A"]);
    assert!(
        http.requests()
            .iter()
            .all(|r| r.header("Authorization") == Some("Bearer test-token"))
    );
}

#[test]
fn drive_listing_pages_and_skips_invalid_names() {
    let (t, drive, http) = default_drive();
    for name in [
        "devices.A.manifest.klsm",
        "devices.A.bundles.1.klsb",
        "devices.A.bundles.2.klsb",
        "devices.A.bundles.10.klsb",
        "devices.A.bundles.3 (1).klsb",
        "devices.A.bundles.03.klsb",
        "devices.A.bundles.0.klsb",
        "devices.A.bundles.99999999999999999999.klsb",
        "devices.bad!id.manifest.klsm",
        "devices.B.manifest.klsm",
        "notes.txt",
    ] {
        drive.add(name, b"x");
    }
    assert_eq!(t.device_ids().unwrap(), ["A", "B"]);
    let mut seqs = t.bundle_sequences("A").unwrap();
    seqs.sort_unstable();
    assert_eq!(seqs, [1, 2, 10]);
    assert!(t.bundle_sequences("B").unwrap().is_empty());
    let lists: Vec<_> = http
        .requests()
        .into_iter()
        .filter(|r| path(&r.url) == "/drive/v3/files")
        .collect();
    assert_eq!(lists.len(), 6); // 11 files, 2 per page; bundle_sequences reused the listing
    assert!(lists.last().unwrap().url.contains("pageToken=10"));
}

#[test]
fn drive_update_patches_the_same_file() {
    let (t, drive, http) = default_drive();
    t.write_manifest(b"v1", "A").unwrap();
    t.write_manifest(b"v2", "A").unwrap();
    let files = drive.state().files.clone();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].data, b"v2");
    assert!(http.requests().iter().any(|r| r.method == "PATCH"
        && path(&r.url) == format!("/upload/drive/v3/files/{}", files[0].id)));
    // A fresh transport (app relaunch) finds the existing file instead of creating a duplicate.
    let again = GoogleDriveTransport::new(fake_authorized(&http, google()));
    again.write_manifest(b"v3", "A").unwrap();
    assert_eq!(drive.state().files.len(), 1);
}

#[test]
fn drive_duplicate_names_resolve_to_the_newest_file() {
    let (t, drive, _) = default_drive();
    drive.add("devices.A.manifest.klsm", b"old");
    drive.add("devices.A.manifest.klsm", b"new");
    assert_eq!(t.read_manifest("A").unwrap().as_deref(), Some(&b"new"[..]));
}

#[test]
fn drive_rejects_invalid_device_ids_and_oversized_files() {
    let (t, drive, http) = make_drive(4);
    assert_eq!(
        t.read_manifest("../x").unwrap_err(),
        SyncError::InvalidDeviceId("../x".into())
    );
    assert_eq!(
        t.write_bundle(b"", "a.b", 1).unwrap_err(),
        SyncError::InvalidDeviceId("a.b".into())
    );
    assert_eq!(
        t.write_manifest(&[0; 5], "A").unwrap_err(),
        SyncError::Oversize
    );
    assert!(http.requests().is_empty());
    drive.add("devices.A.bundles.1.klsb", &[0; 5]);
    assert_eq!(t.read_bundle("A", 1).unwrap_err(), SyncError::Oversize);
}

#[test]
fn drive_refuses_an_upload_location_outside_google() {
    let (t, drive, http) = default_drive();
    drive.state().location_host = "evil.example".into();
    assert!(t.write_manifest(b"m", "A").is_err());
    assert!(
        !http
            .requests()
            .iter()
            .any(|r| host(&r.url) == "evil.example")
    );
    // Look-alike hosts don't pass either.
    drive.state().location_host = "googleapis.com.evil.example".into();
    assert!(t.write_manifest(b"m", "A").is_err());
    drive.state().location_host = "evilgoogleapis.com".into();
    assert!(t.write_manifest(b"m", "A").is_err());
}

#[test]
fn drive_poll_calls_on_change_only_when_the_feed_has_changes() {
    let (t, drive, _) = default_drive();
    let fired = Arc::new(AtomicUsize::new(0));
    let f = fired.clone();
    t.start_watching(Box::new(move || {
        f.fetch_add(1, Ordering::SeqCst);
    }))
    .unwrap(); // its first tick fetches the start token
    t.poll_once();
    assert_eq!(fired.load(Ordering::SeqCst), 0);
    drive.state().change_batches = vec![vec!["f1".into()]];
    t.poll_once();
    assert_eq!(fired.load(Ordering::SeqCst), 1);
    t.poll_once();
    assert_eq!(fired.load(Ordering::SeqCst), 1);
    t.stop_watching();
    drive.state().change_batches = vec![vec!["f2".into()]];
    t.poll_once();
    assert_eq!(fired.load(Ordering::SeqCst), 1);
}

#[test]
fn drive_key_file_round_trips_and_is_not_a_device() {
    let (t, drive, _) = default_drive();
    assert_eq!(t.read_key_file().unwrap(), None);
    t.write_key_file(b"{}").unwrap();
    assert_eq!(drive.names(), ["sync-key"]);
    assert_eq!(t.read_key_file().unwrap().as_deref(), Some(&b"{}"[..]));
    assert!(t.device_ids().unwrap().is_empty());
    assert!(t.key_file_storage().is_some());
}
