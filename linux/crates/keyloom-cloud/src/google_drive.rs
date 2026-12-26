//! Keyloom's encrypted sync files in the user's Google Drive appDataFolder (port of `GoogleDriveTransport.swift`;
//! scope drive.appdata: hidden, app-private). Flat names, '.'-separated (device IDs allow only [A-Za-z0-9_-], so '.'
//! can't be forged into one):
//!
//! ```text
//! devices.<deviceID>.manifest.klsm
//! devices.<deviceID>.bundles.<sequence>.klsb
//! sync-key
//! ```
//!
//! Drive allows duplicate names: the most recently modified file wins (ties: the greater id), so every device picks
//! the same one. No push without a public server, so `start_watching` polls the changes feed.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use keyloom_sync::{
    ChangeHandler, SyncError, SyncKeyFileStorage, SyncLimits, SyncTransport,
    is_valid_sync_device_id,
};
use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::http::{AuthorizedClient, HttpRequest, is_https_on, percent_encode, url_with_query};
use crate::poller::Poller;
use crate::watch::{Callback, Watch};

const API: &str = "https://www.googleapis.com/drive/v3";
const UPLOAD_API: &str = "https://www.googleapis.com/upload/drive/v3/files";
const KEY_NAME: &str = "sync-key"; // not "devices.…", so device_ids() skips it

pub struct GoogleDriveTransport {
    inner: Arc<Inner>,
    poll_interval: Duration,
}

struct Inner {
    client: AuthorizedClient,
    max_file_bytes: usize,
    /// name → file id from the last listing.
    cache: Mutex<Option<HashMap<String, String>>>,
    watch: Watch,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DriveFile {
    id: String,
    name: String,
    modified_time: Option<String>,
}

impl DriveFile {
    /// RFC 3339 UTC timestamps from one server compare correctly as strings.
    fn is_newer(&self, other: &DriveFile) -> bool {
        (self.modified_time.as_deref().unwrap_or(""), &self.id)
            > (other.modified_time.as_deref().unwrap_or(""), &other.id)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileList {
    files: Option<Vec<DriveFile>>,
    next_page_token: Option<String>,
}

#[derive(Deserialize)]
struct Created {
    id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StartToken {
    start_page_token: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Change {
    #[serde(rename = "fileId")]
    _file_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Changes {
    changes: Option<Vec<Change>>,
    new_start_page_token: Option<String>,
    next_page_token: Option<String>,
}

fn decode<T: DeserializeOwned>(data: &[u8]) -> Result<T, SyncError> {
    serde_json::from_slice(data)
        .map_err(|_| SyncError::Transport("Google Drive sent an unexpected answer".into()))
}

/// Strict "<positive integer>.klsb" after `prefix`, like FolderTransport: skips "3 (1).klsb" copies and leading zeros.
pub(crate) fn bundle_sequence(name: &str, prefix: &str) -> Option<i64> {
    let digits = name.strip_prefix(prefix)?.strip_suffix(".klsb")?;
    if !(1..=18).contains(&digits.len())
        || digits.starts_with('0')
        || !digits.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    digits.parse().ok()
}

impl GoogleDriveTransport {
    pub fn new(client: AuthorizedClient) -> Self {
        Self::with_options(
            client,
            Duration::from_secs(30),
            SyncLimits::default().max_envelope_bytes,
        )
    }

    pub fn with_options(
        client: AuthorizedClient,
        poll_interval: Duration,
        max_file_bytes: usize,
    ) -> Self {
        GoogleDriveTransport {
            inner: Arc::new(Inner {
                client,
                max_file_bytes,
                cache: Mutex::new(None),
                watch: Watch::default(),
            }),
            poll_interval,
        }
    }

    pub fn poll_interval(&self) -> Duration {
        self.poll_interval
    }

    pub fn max_file_bytes(&self) -> usize {
        self.inner.max_file_bytes
    }

    fn device_name(id: &str) -> Result<String, SyncError> {
        if !is_valid_sync_device_id(id) {
            return Err(SyncError::InvalidDeviceId(id.to_string()));
        }
        Ok(format!("devices.{id}."))
    }

    /// One poll tick, synchronously; tests drive this instead of waiting for the timer.
    pub fn poll_once(&self) {
        self.inner.poll();
    }
}

impl Inner {
    fn cache(&self) -> std::sync::MutexGuard<'_, Option<HashMap<String, String>>> {
        self.cache.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn names(&self) -> Result<HashMap<String, String>, SyncError> {
        if let Some(cached) = self.cache().clone() {
            return Ok(cached);
        }
        self.refresh()
    }

    // shortcut: a full appDataFolder listing per sync run, O(files); upgrade to the changes feed or per-device
    // `name contains` queries if folders grow large.
    fn refresh(&self) -> Result<HashMap<String, String>, SyncError> {
        let mut best: HashMap<String, DriveFile> = HashMap::new();
        let mut token: Option<String> = None;
        loop {
            let mut query = vec![
                ("spaces", "appDataFolder"),
                ("fields", "nextPageToken,files(id,name,modifiedTime)"),
                ("pageSize", "1000"),
            ];
            if let Some(t) = &token {
                query.push(("pageToken", t));
            }
            let url = url_with_query(&format!("{API}/files"), &query);
            let page: FileList =
                decode(&self.client.send(HttpRequest::new("GET", url), &[])?.body)?;
            for file in page.files.unwrap_or_default() {
                if best.get(&file.name).is_none_or(|b| file.is_newer(b)) {
                    best.insert(file.name.clone(), file);
                }
            }
            token = page.next_page_token;
            if token.is_none() {
                break;
            }
        }
        let ids: HashMap<String, String> = best.into_iter().map(|(n, f)| (n, f.id)).collect();
        *self.cache() = Some(ids.clone());
        Ok(ids)
    }

    fn forget(&self, name: &str) {
        if let Some(c) = self.cache().as_mut() {
            c.remove(name);
        }
    }

    fn read(&self, name: &str) -> Result<Option<Vec<u8>>, SyncError> {
        let Some(id) = self.names()?.get(name).cloned() else {
            return Ok(None);
        };
        let url = url_with_query(
            &format!("{API}/files/{}", percent_encode(&id, b"")),
            &[("alt", "media")],
        );
        let response = self.client.send(HttpRequest::new("GET", url), &[404])?;
        if response.status == 404 {
            self.forget(name);
            return Ok(None);
        }
        if response.body.len() > self.max_file_bytes {
            return Err(SyncError::Oversize);
        }
        Ok(Some(response.body))
    }

    /// Resumable uploads for creates and updates alike: one path for every size up to 8 MiB (simple and multipart
    /// uploads are documented for ≤ 5 MB only), at the cost of one extra request per write.
    fn write(&self, data: &[u8], name: &str) -> Result<(), SyncError> {
        if data.len() > self.max_file_bytes {
            return Err(SyncError::Oversize);
        }
        if let Some(id) = self.names()?.get(name).cloned() {
            let url = url_with_query(
                &format!("{UPLOAD_API}/{}", percent_encode(&id, b"")),
                &[("uploadType", "resumable")],
            );
            if self.upload(data, HttpRequest::new("PATCH", url))?.is_some() {
                return Ok(());
            }
            self.forget(name); // deleted behind our back: create it again
        }
        let metadata = serde_json::json!({ "name": name, "parents": ["appDataFolder"] });
        let session = HttpRequest::new(
            "POST",
            url_with_query(UPLOAD_API, &[("uploadType", "resumable")]),
        )
        .with_body(
            metadata.to_string().into_bytes(),
            "application/json; charset=UTF-8",
        );
        let Some(id) = self.upload(data, session)? else {
            return Err(SyncError::Transport(format!(
                "Google Drive refused to create {name}"
            )));
        };
        if let Some(c) = self.cache().as_mut() {
            c.insert(name.to_string(), id);
        }
        Ok(())
    }

    /// Opens a resumable session, then sends the bytes in one PUT. The file id, or None when the file is gone (404).
    fn upload(&self, data: &[u8], mut start: HttpRequest) -> Result<Option<String>, SyncError> {
        start.set_header("X-Upload-Content-Type", "application/octet-stream");
        start.set_header("X-Upload-Content-Length", &data.len().to_string());
        let response = self.client.send(start, &[404])?;
        if response.status == 404 {
            return Ok(None);
        }
        // The PUT carries our bearer token: only ever send it to Google.
        let location = response
            .header("Location")
            .filter(|l| is_https_on(l, "googleapis.com", true))
            .ok_or_else(|| {
                SyncError::Transport("Google Drive didn't return a valid upload location".into())
            })?;
        let put =
            HttpRequest::new("PUT", location).with_body(data.to_vec(), "application/octet-stream");
        let body = self.client.send(put, &[])?.body;
        Ok(Some(decode::<Created>(&body)?.id))
    }

    fn poll(&self) {
        let _serial = self.watch.poll_guard();
        let Some((on_change, token, generation)) = self.watch.current() else {
            return;
        };
        // Offline or throttled: try again next tick; the sync run reports errors.
        let _ = self.poll_step(&on_change, token, generation);
    }

    fn poll_step(
        &self,
        on_change: &Callback,
        token: Option<String>,
        generation: u64,
    ) -> Result<(), SyncError> {
        let Some(token) = token else {
            let start = self.client.send(
                HttpRequest::new("GET", format!("{API}/changes/startPageToken")),
                &[],
            )?;
            let t: StartToken = decode(&start.body)?;
            self.watch.set_cursor(generation, Some(t.start_page_token));
            return Ok(());
        };
        let query = [
            ("pageToken", token.as_str()),
            ("spaces", "appDataFolder"),
            ("fields", "newStartPageToken,nextPageToken,changes(fileId)"),
        ];
        let response = self.client.send(
            HttpRequest::new("GET", url_with_query(&format!("{API}/changes"), &query)),
            &[400, 404, 410],
        )?;
        if !(200..300).contains(&response.status) {
            self.watch.set_cursor(generation, None); // token rejected: start over and sync once to cover the gap
            on_change();
            return Ok(());
        }
        let page: Changes = decode(&response.body)?;
        // The rest of a long feed comes next tick.
        let next = page
            .new_start_page_token
            .or(page.next_page_token)
            .unwrap_or(token);
        self.watch.set_cursor(generation, Some(next));
        if !page.changes.unwrap_or_default().is_empty() {
            on_change();
        }
        Ok(())
    }
}

impl SyncTransport for GoogleDriveTransport {
    /// Starts every sync run, so it takes the fresh listing the rest of the run reads from.
    fn device_ids(&self) -> Result<Vec<String>, SyncError> {
        let ids: BTreeSet<String> = self
            .inner
            .refresh()?
            .keys()
            .filter_map(|name| {
                let parts: Vec<&str> = name.split('.').collect();
                (parts.len() >= 4 && parts[0] == "devices" && is_valid_sync_device_id(parts[1]))
                    .then(|| parts[1].to_string())
            })
            .collect();
        Ok(ids.into_iter().collect())
    }

    fn read_manifest(&self, device_id: &str) -> Result<Option<Vec<u8>>, SyncError> {
        self.inner
            .read(&format!("{}manifest.klsm", Self::device_name(device_id)?))
    }

    fn write_manifest(&self, data: &[u8], device_id: &str) -> Result<(), SyncError> {
        self.inner.write(
            data,
            &format!("{}manifest.klsm", Self::device_name(device_id)?),
        )
    }

    fn bundle_sequences(&self, device_id: &str) -> Result<Vec<i64>, SyncError> {
        let prefix = format!("{}bundles.", Self::device_name(device_id)?);
        Ok(self
            .inner
            .names()?
            .keys()
            .filter_map(|n| bundle_sequence(n, &prefix))
            .collect())
    }

    fn read_bundle(&self, device_id: &str, sequence: i64) -> Result<Option<Vec<u8>>, SyncError> {
        self.inner.read(&format!(
            "{}bundles.{sequence}.klsb",
            Self::device_name(device_id)?
        ))
    }

    fn write_bundle(&self, data: &[u8], device_id: &str, sequence: i64) -> Result<(), SyncError> {
        self.inner.write(
            data,
            &format!("{}bundles.{sequence}.klsb", Self::device_name(device_id)?),
        )
    }

    /// Polls the appDataFolder changes feed every `poll_interval` on a background thread (the first tick, right away,
    /// fetches the start token); replaces any previous watcher.
    fn start_watching(&self, on_change: ChangeHandler) -> Result<(), SyncError> {
        self.inner.watch.stop();
        let generation = {
            let mut s = self.inner.watch.state();
            s.on_change = Some(Arc::from(on_change));
            s.generation
        };
        let weak: Weak<Inner> = Arc::downgrade(&self.inner);
        let poller = Poller::start(self.poll_interval, true, move || {
            if let Some(inner) = weak.upgrade() {
                inner.poll();
            }
        })
        .map_err(|e| SyncError::Transport(format!("couldn't start watching: {e}")))?;
        self.inner.watch.adopt(generation, poller);
        Ok(())
    }

    fn stop_watching(&self) {
        self.inner.watch.stop();
    }

    fn key_file_storage(&self) -> Option<&dyn SyncKeyFileStorage> {
        Some(self)
    }
}

impl SyncKeyFileStorage for GoogleDriveTransport {
    fn read_key_file(&self) -> Result<Option<Vec<u8>>, SyncError> {
        self.inner.read(KEY_NAME)
    }

    fn write_key_file(&self, data: &[u8]) -> Result<(), SyncError> {
        self.inner.write(data, KEY_NAME)
    }
}

impl Drop for GoogleDriveTransport {
    fn drop(&mut self) {
        self.inner.watch.stop();
    }
}
