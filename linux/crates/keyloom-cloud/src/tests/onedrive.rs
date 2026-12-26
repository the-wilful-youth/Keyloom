//! Port of OneDriveTransportTests.swift against an in-memory App Folder answering the Graph calls.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use keyloom_sync::{SyncError, SyncLimits, SyncTransport};
use serde_json::json;

use super::fake::*;
use crate::*;

const BASE: &str = "https://graph.microsoft.com/v1.0/me/drive/special/approot:/";

#[derive(Default)]
struct OneDriveState {
    files: HashMap<String, Vec<u8>>, // path under the app folder → bytes
    page_size: usize,
    uploads: HashMap<String, Vec<u8>>,
    chunk_requests: Vec<HttpRequest>,
    next_upload: usize,
}

#[derive(Clone)]
struct FakeOneDrive(Arc<Mutex<OneDriveState>>);

fn percent_decode(s: &str) -> String {
    url::form_urlencoded::parse(format!("x={}", s.replace('+', "%2B")).as_bytes())
        .next()
        .unwrap()
        .1
        .into_owned()
}

impl FakeOneDrive {
    fn new() -> Self {
        FakeOneDrive(Arc::new(Mutex::new(OneDriveState {
            page_size: 200,
            ..OneDriveState::default()
        })))
    }

    fn state(&self) -> std::sync::MutexGuard<'_, OneDriveState> {
        self.0.lock().unwrap()
    }

    fn handle(&self, r: &HttpRequest) -> Reply {
        let mut s = self.state();
        let url = r.url.as_str();
        if url.starts_with("https://upload.example.com/") {
            let id = url.rsplit('/').next().unwrap().to_string();
            return Self::chunk(&mut s, r, &id);
        }
        if url.starts_with("https://graph.microsoft.com/v1.0/page?") {
            let q = query(url);
            return Self::list(&s, &q["path"], q["skip"].parse().unwrap());
        }
        let Some(rest) = url.strip_prefix(BASE) else {
            return Reply::status(400);
        };
        let Some(sep) = rest.find(":/") else {
            return Reply::status(400);
        };
        let path = percent_decode(&rest[..sep]);
        let action = &rest[sep + 2..];
        match (r.method.as_str(), action) {
            ("GET", "content") => s
                .files
                .get(&path)
                .map_or(Reply::status(404), |d| Reply::body(d.clone())),
            ("PUT", "content") => {
                s.files.insert(path.clone(), r.body.clone());
                Reply::json(json!({ "name": path }))
            }
            ("POST", "createUploadSession") => {
                s.next_upload += 1;
                let id = format!("up{}", s.next_upload);
                s.uploads.insert(id.clone(), Vec::new());
                s.files.insert(format!(".upload-{id}"), path.into_bytes());
                Reply::json(
                    json!({"uploadUrl": format!("https://upload.example.com/session/{id}")}),
                )
            }
            ("GET", a) if a.starts_with("children?") => Self::list(&s, &path, 0),
            _ => Reply::status(400),
        }
    }

    fn list(s: &OneDriveState, path: &str, skip: usize) -> Reply {
        let mut names: BTreeMap<String, bool> = BTreeMap::new(); // child name → is folder
        let prefix = format!("{path}/");
        for key in s.files.keys() {
            if let Some(rest) = key.strip_prefix(&prefix) {
                let mut parts = rest.split('/');
                let first = parts.next().unwrap().to_string();
                let deeper = parts.next().is_some();
                let e = names.entry(first).or_insert(false);
                *e = *e || deeper;
            }
        }
        if names.is_empty() {
            return Reply::status(404);
        }
        let items: Vec<_> = names
            .iter()
            .skip(skip)
            .take(s.page_size)
            .map(|(n, folder)| {
                if *folder {
                    json!({"name": n, "folder": {"childCount": 1}})
                } else {
                    json!({"name": n, "file": {}})
                }
            })
            .collect();
        let mut body = json!({ "value": items });
        if skip + s.page_size < names.len() {
            let mut u = url::Url::parse("https://graph.microsoft.com/v1.0/page").unwrap();
            u.query_pairs_mut()
                .append_pair("path", path)
                .append_pair("skip", &(skip + s.page_size).to_string());
            body["@odata.nextLink"] = json!(u.to_string());
        }
        Reply::json(body)
    }

    fn chunk(s: &mut OneDriveState, r: &HttpRequest, id: &str) -> Reply {
        s.chunk_requests.push(r.clone());
        let range: Vec<usize> = r.header("Content-Range").unwrap()[6..]
            .split(['-', '/'])
            .map(|p| p.parse().unwrap())
            .collect();
        if s.uploads[id].len() != range[0] || range[1] - range[0] + 1 != r.body.len() {
            return Reply::status(416);
        }
        s.uploads.get_mut(id).unwrap().extend_from_slice(&r.body);
        if range[1] + 1 != range[2] {
            return Reply::json_status(
                json!({"nextExpectedRanges": [format!("{}-", range[1] + 1)]}),
                202,
            );
        }
        let target = String::from_utf8(s.files.remove(&format!(".upload-{id}")).unwrap()).unwrap();
        let data = s.uploads.remove(id).unwrap();
        s.files.insert(target, data);
        Reply::json_status(json!({"name": "done"}), 201)
    }
}

fn make_transport(
    drive: &FakeOneDrive,
    max_file_bytes: usize,
) -> (OneDriveTransport, Arc<FakeHttp>) {
    let d = drive.clone();
    let http = FakeHttp::new(move |r| d.handle(r));
    let t = OneDriveTransport::with_options(
        fake_authorized(&http, microsoft()),
        Duration::from_secs(3600),
        max_file_bytes,
    );
    (t, http)
}

fn default_transport(drive: &FakeOneDrive) -> (OneDriveTransport, Arc<FakeHttp>) {
    make_transport(drive, SyncLimits::default().max_envelope_bytes)
}

#[test]
fn manifest_and_bundle_round_trip() {
    let drive = FakeOneDrive::new();
    let (t, _) = default_transport(&drive);
    t.write_manifest(b"m", "dev_A").unwrap();
    t.write_bundle(b"b7", "dev_A", 7).unwrap();
    assert_eq!(
        drive.state().files["keyloom-sync/v1/devices/dev_A/manifest.klsm"],
        b"m"
    );
    assert_eq!(
        t.read_manifest("dev_A").unwrap().as_deref(),
        Some(&b"m"[..])
    );
    assert_eq!(
        t.read_bundle("dev_A", 7).unwrap().as_deref(),
        Some(&b"b7"[..])
    );
    t.write_manifest(b"m2", "dev_A").unwrap(); // replaces
    assert_eq!(
        t.read_manifest("dev_A").unwrap().as_deref(),
        Some(&b"m2"[..])
    );
}

#[test]
fn listing_follows_next_link_and_skips_invalid_names() {
    let drive = FakeOneDrive::new();
    drive.state().page_size = 2;
    let d = "keyloom-sync/v1/devices";
    {
        let mut s = drive.state();
        for name in ["a", "b", "c-1", "bad name", "-x"] {
            s.files
                .insert(format!("{d}/{name}/manifest.klsm"), Vec::new());
        }
        s.files.insert(format!("{d}/stray.txt"), Vec::new()); // a file, not a device folder
        for name in [
            "1.klsb",
            "12.klsb",
            "5 (1).klsb",
            "07.klsb",
            "x.tmp",
            "0.klsb",
            "99999999999999999999.klsb",
        ] {
            s.files.insert(format!("{d}/a/bundles/{name}"), Vec::new());
        }
        s.files
            .insert(format!("{d}/a/bundles/3.klsb/inner"), Vec::new()); // a folder named like a bundle
    }
    let (t, http) = default_transport(&drive);
    let mut ids = t.device_ids().unwrap();
    ids.sort();
    assert_eq!(ids, ["a", "b", "c-1"]);
    assert!(http.requests().iter().any(|r| path(&r.url) == "/v1.0/page"));
    let mut seqs = t.bundle_sequences("a").unwrap();
    seqs.sort_unstable();
    assert_eq!(seqs, [1, 12]);
}

#[test]
fn missing_folder_and_file_are_empty() {
    let drive = FakeOneDrive::new();
    let (t, _) = default_transport(&drive);
    assert!(t.device_ids().unwrap().is_empty());
    assert!(t.bundle_sequences("dev").unwrap().is_empty());
    assert_eq!(t.read_manifest("dev").unwrap(), None);
    assert_eq!(t.read_bundle("dev", 1).unwrap(), None);
}

#[test]
fn invalid_device_id_throws_without_requests() {
    let drive = FakeOneDrive::new();
    let (t, http) = default_transport(&drive);
    assert_eq!(
        t.read_manifest("../x").unwrap_err(),
        SyncError::InvalidDeviceId("../x".into())
    );
    assert_eq!(
        t.write_bundle(b"", "a/b", 1).unwrap_err(),
        SyncError::InvalidDeviceId("a/b".into())
    );
    assert_eq!(
        t.bundle_sequences("").unwrap_err(),
        SyncError::InvalidDeviceId(String::new())
    );
    assert!(http.requests().is_empty());
}

#[test]
fn large_write_uses_upload_session_without_authorization() {
    let drive = FakeOneDrive::new();
    let (t, http) = default_transport(&drive);
    let mut data = vec![7u8; 5 << 20];
    let len = data.len();
    for (i, offset) in [0, 3_276_799, 3_276_800, len - 1].into_iter().enumerate() {
        data[offset] = i as u8 + 1; // marks chunk edges
    }
    t.write_bundle(&data, "dev", 2).unwrap();
    let s = drive.state();
    assert_eq!(s.files["keyloom-sync/v1/devices/dev/bundles/2.klsb"], data);
    assert_eq!(s.chunk_requests.len(), 2);
    assert!(
        s.chunk_requests
            .iter()
            .all(|r| r.header("Authorization").is_none())
    );
    assert!(
        s.chunk_requests[..s.chunk_requests.len() - 1]
            .iter()
            .all(|r| r.body.len() % 327_680 == 0)
    );
    assert_eq!(
        s.chunk_requests[0].header("Content-Range"),
        Some("bytes 0-3276799/5242880")
    );
    let requests = http.requests();
    let session = requests
        .iter()
        .find(|r| r.url.ends_with(":/createUploadSession"))
        .unwrap();
    assert_eq!(session.header("Authorization"), Some("Bearer test-token"));
    assert!(
        !requests
            .iter()
            .any(|r| r.method == "PUT" && r.url.ends_with(":/content"))
    );
}

#[test]
fn oversized_write_is_refused() {
    let drive = FakeOneDrive::new();
    let (t, http) = make_transport(&drive, 10);
    assert_eq!(
        t.write_manifest(&[0; 11], "dev").unwrap_err(),
        SyncError::Oversize
    );
    assert!(http.requests().is_empty());
}

#[test]
fn non_graph_next_link_is_refused() {
    let http = FakeHttp::new(|r| {
        if host(&r.url) == "graph.microsoft.com" {
            Reply::json(
                json!({"value": [{"name": "a", "folder": {}}], "@odata.nextLink": "https://evil.example.com/next"}),
            )
        } else {
            Reply::ok()
        }
    });
    let t = OneDriveTransport::new(fake_authorized(&http, microsoft()));
    assert!(t.device_ids().is_err());
    assert!(
        http.requests()
            .iter()
            .all(|r| host(&r.url) == "graph.microsoft.com")
    );
}

#[test]
fn polling_calls_on_change_only_for_delta_items_and_resets_on_gone() {
    let link = |token: &str| {
        format!("https://graph.microsoft.com/v1.0/me/drive/special/approot/delta?token={token}")
    };
    let http = FakeHttp::new(move |r| match query(&r.url)["token"].as_str() {
        "latest" => Reply::json(json!({"value": [], "@odata.deltaLink": link("A")})),
        "A" => Reply::json(json!({"value": [], "@odata.nextLink": link("A2")})),
        "A2" => Reply::json(
            json!({"value": [{"id": "1", "name": "5.klsb"}], "@odata.deltaLink": link("B")}),
        ),
        "B" => Reply::json(json!({"value": [], "@odata.deltaLink": link("C")})),
        "C" => Reply::status(410),
        _ => Reply::status(500),
    });
    let t = OneDriveTransport::with_options(
        fake_authorized(&http, microsoft()),
        Duration::from_secs(3600),
        SyncLimits::default().max_envelope_bytes,
    );
    let calls = Arc::new(AtomicUsize::new(0));
    let c = calls.clone();
    t.start_watching(Box::new(move || {
        c.fetch_add(1, Ordering::SeqCst);
    }))
    .unwrap();
    let n = || calls.load(Ordering::SeqCst);
    assert_eq!(n(), 0); // taking the cursor isn't a change
    t.poll_once(); // A → A2: one item
    assert_eq!(n(), 1);
    t.poll_once(); // B: nothing
    assert_eq!(n(), 1);
    t.poll_once(); // C: 410 → reset, one change
    assert_eq!(n(), 2);
    t.poll_once(); // fetches token=latest again, no change
    assert_eq!(n(), 2);
    let latest = http
        .requests()
        .iter()
        .filter(|r| url::Url::parse(&r.url).unwrap().query() == Some("token=latest"))
        .count();
    assert_eq!(latest, 2);
    t.stop_watching();
    t.poll_once(); // stopped: no request
    assert_eq!(http.requests().len(), 6);
}
