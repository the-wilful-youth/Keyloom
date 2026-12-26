//! The signed-in user's OneDrive App Folder (port of `OneDriveTransport.swift`; Microsoft Graph, scope
//! Files.ReadWrite.AppFolder), laid out like FolderTransport:
//!
//! ```text
//! approot:/keyloom-sync/v1/devices/<deviceID>/manifest.klsm
//! approot:/keyloom-sync/v1/devices/<deviceID>/bundles/<sequence>.klsb
//! approot:/keyloom-sync/v1/sync-key
//! ```
//!
//! Graph has no push without a public webhook endpoint, so watching polls the delta feed every `poll_interval`.

use std::sync::{Arc, Weak};
use std::time::Duration;

use keyloom_sync::{
    ChangeHandler, SyncError, SyncKeyFileStorage, SyncLimits, SyncTransport,
    is_valid_sync_device_id,
};
use serde::Deserialize;
use serde::de::{DeserializeOwned, IgnoredAny};

use crate::google_drive::bundle_sequence;
use crate::http::{AuthorizedClient, HttpRequest, is_https_on, percent_encode};
use crate::poller::Poller;
use crate::watch::{Callback, Watch};

pub(crate) const BASE: &str = "https://graph.microsoft.com/v1.0/me/drive/special/approot";
const DEVICES_PATH: &str = "keyloom-sync/v1/devices";
const KEY_PATH: &str = "keyloom-sync/v1/sync-key";

pub struct OneDriveTransport {
    inner: Arc<Inner>,
    poll_interval: Duration,
}

struct Inner {
    client: AuthorizedClient,
    max_file_bytes: usize,
    watch: Watch,
}

#[derive(Deserialize)]
struct Item {
    name: String,
    folder: Option<IgnoredAny>,
    file: Option<IgnoredAny>,
}

#[derive(Deserialize)]
struct Page<T> {
    value: Vec<T>,
    #[serde(rename = "@odata.nextLink")]
    next_link: Option<String>,
    #[serde(rename = "@odata.deltaLink")]
    delta_link: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UploadSession {
    upload_url: String,
}

fn decode<T: DeserializeOwned>(data: &[u8]) -> Result<T, SyncError> {
    serde_json::from_slice(data)
        .map_err(|_| SyncError::Transport("OneDrive sent an unexpected answer".into()))
}

/// Server-supplied links carry our bearer token, so only Graph itself is followed.
pub(crate) fn graph_url(link: &str) -> Result<String, SyncError> {
    if !is_https_on(link, "graph.microsoft.com", false) {
        return Err(SyncError::Transport(
            "OneDrive sent a link outside Microsoft Graph".into(),
        ));
    }
    Ok(link.to_string())
}

/// `approot:/<path>:<suffix>`, every segment percent-encoded.
fn item_url(path: &str, suffix: &str) -> String {
    let encoded: Vec<String> = path
        .split('/')
        .filter(|s| !s.is_empty())
        .map(|s| percent_encode(s, b"-._~"))
        .collect();
    format!("{BASE}:/{}:{suffix}", encoded.join("/"))
}

fn device_path(id: &str) -> Result<String, SyncError> {
    if !is_valid_sync_device_id(id) {
        return Err(SyncError::InvalidDeviceId(id.to_string()));
    }
    Ok(format!("{DEVICES_PATH}/{id}"))
}

impl OneDriveTransport {
    pub const SIMPLE_UPLOAD_LIMIT: usize = 4 << 20;
    /// Graph wants upload-session chunks in multiples of 320 KiB.
    pub const CHUNK_BYTES: usize = 3_276_800;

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
        OneDriveTransport {
            inner: Arc::new(Inner {
                client,
                max_file_bytes,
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

    /// One poll: follows the delta pages and calls the change handler if any item changed. Errors wait for the next
    /// tick. Tests drive this instead of waiting for the timer.
    pub fn poll_once(&self) {
        self.inner.poll();
    }
}

impl Inner {
    /// A missing folder (404) lists as empty.
    fn children(&self, path: &str) -> Result<Vec<Item>, SyncError> {
        let mut url = item_url(path, "/children?$select=name,folder,file&$top=200");
        let mut items = Vec::new();
        loop {
            let response = self.client.send(HttpRequest::new("GET", url), &[404])?;
            if response.status == 404 {
                return Ok(items);
            }
            let page: Page<Item> = decode(&response.body)?;
            items.extend(page.value);
            match page.next_link {
                Some(next) => url = graph_url(&next)?,
                None => return Ok(items),
            }
        }
    }

    /// Graph answers 302 to a pre-authenticated download URL; the HTTP client follows it (without our token).
    fn read(&self, path: &str) -> Result<Option<Vec<u8>>, SyncError> {
        let response = self
            .client
            .send(HttpRequest::new("GET", item_url(path, "/content")), &[404])?;
        if response.status == 404 {
            return Ok(None);
        }
        if response.body.len() > self.max_file_bytes {
            return Err(SyncError::Oversize);
        }
        Ok(Some(response.body))
    }

    /// PUT replaces the file atomically and creates missing folders; large files go through an upload session.
    fn write(&self, data: &[u8], path: &str) -> Result<(), SyncError> {
        if data.len() > self.max_file_bytes {
            return Err(SyncError::Oversize);
        }
        if data.len() <= OneDriveTransport::SIMPLE_UPLOAD_LIMIT {
            let put = HttpRequest::new("PUT", item_url(path, "/content"))
                .with_body(data.to_vec(), "application/octet-stream");
            self.client.send(put, &[])?;
            return Ok(());
        }
        let body = br#"{"item":{"@microsoft.graph.conflictBehavior":"replace"}}"#.to_vec();
        let session = HttpRequest::new("POST", item_url(path, "/createUploadSession"))
            .with_body(body, "application/json");
        let upload: UploadSession = decode(&self.client.send(session, &[])?.body)?;
        if !upload.upload_url.starts_with("https://")
            || url::Url::parse(&upload.upload_url).is_err()
        {
            return Err(SyncError::Transport(
                "OneDrive sent an unusable upload link".into(),
            ));
        }
        // shortcut: a failed upload is not cancelled (DELETE uploadUrl); Graph expires the session on its own.
        let mut offset = 0;
        while offset < data.len() {
            let end = (offset + OneDriveTransport::CHUNK_BYTES).min(data.len());
            let mut request = HttpRequest::new("PUT", upload.upload_url.as_str());
            request.body = data[offset..end].to_vec();
            request.set_header(
                "Content-Range",
                &format!("bytes {offset}-{}/{}", end - 1, data.len()),
            );
            // The upload URL is pre-authenticated; Graph docs say an Authorization header here makes the upload fail.
            let response = self.client.http.send(&request)?;
            let expected: &[u16] = if end == data.len() {
                &[200, 201]
            } else {
                &[202]
            };
            if !expected.contains(&response.status) {
                return Err(SyncError::Transport(format!(
                    "{} answered with HTTP status {}",
                    self.client.provider, response.status
                )));
            }
            offset = end;
        }
        Ok(())
    }

    fn latest_delta_link(&self) -> Result<String, SyncError> {
        let response = self.client.send(
            HttpRequest::new("GET", format!("{BASE}/delta?token=latest")),
            &[],
        )?;
        let link = decode::<Page<IgnoredAny>>(&response.body)?
            .delta_link
            .ok_or_else(|| SyncError::Transport("OneDrive sent no delta link".into()))?;
        graph_url(&link)
    }

    fn poll(&self) {
        let _serial = self.watch.poll_guard();
        let Some((on_change, start, generation)) = self.watch.current() else {
            return;
        };
        // Offline, throttled or signed out: the next tick tries again.
        let _ = self.poll_step(&on_change, start, generation);
    }

    fn poll_step(
        &self,
        on_change: &Callback,
        start: Option<String>,
        generation: u64,
    ) -> Result<(), SyncError> {
        let Some(mut url) = start else {
            let link = self.latest_delta_link()?;
            self.watch.set_cursor(generation, Some(link));
            return Ok(());
        };
        let mut changed = false;
        loop {
            let response = self.client.send(HttpRequest::new("GET", url), &[410])?;
            if response.status == 410 {
                // Cursor expired: resync from now and let the engine do a full pass.
                self.watch.set_cursor(generation, None);
                on_change();
                return Ok(());
            }
            let page: Page<IgnoredAny> = decode(&response.body)?;
            changed = changed || !page.value.is_empty();
            if let Some(next) = page.next_link {
                url = graph_url(&next)?;
                continue;
            }
            let link = page
                .delta_link
                .ok_or_else(|| SyncError::Transport("OneDrive sent no delta link".into()))?;
            self.watch.set_cursor(generation, Some(graph_url(&link)?));
            break;
        }
        if changed {
            on_change();
        }
        Ok(())
    }
}

impl SyncTransport for OneDriveTransport {
    fn device_ids(&self) -> Result<Vec<String>, SyncError> {
        Ok(self
            .inner
            .children(DEVICES_PATH)?
            .into_iter()
            .filter(|i| i.folder.is_some() && is_valid_sync_device_id(&i.name))
            .map(|i| i.name)
            .collect())
    }

    fn read_manifest(&self, device_id: &str) -> Result<Option<Vec<u8>>, SyncError> {
        self.inner
            .read(&format!("{}/manifest.klsm", device_path(device_id)?))
    }

    fn write_manifest(&self, data: &[u8], device_id: &str) -> Result<(), SyncError> {
        self.inner
            .write(data, &format!("{}/manifest.klsm", device_path(device_id)?))
    }

    fn bundle_sequences(&self, device_id: &str) -> Result<Vec<i64>, SyncError> {
        let path = format!("{}/bundles", device_path(device_id)?);
        Ok(self
            .inner
            .children(&path)?
            .into_iter()
            .filter(|i| i.file.is_some())
            .filter_map(|i| bundle_sequence(&i.name, ""))
            .collect())
    }

    fn read_bundle(&self, device_id: &str, sequence: i64) -> Result<Option<Vec<u8>>, SyncError> {
        self.inner.read(&format!(
            "{}/bundles/{sequence}.klsb",
            device_path(device_id)?
        ))
    }

    fn write_bundle(&self, data: &[u8], device_id: &str, sequence: i64) -> Result<(), SyncError> {
        self.inner.write(
            data,
            &format!("{}/bundles/{sequence}.klsb", device_path(device_id)?),
        )
    }

    /// Takes a delta cursor now (so only later changes count), then polls every `poll_interval` on a background
    /// thread; replaces any previous watcher.
    fn start_watching(&self, on_change: ChangeHandler) -> Result<(), SyncError> {
        self.inner.watch.stop();
        let link = self.inner.latest_delta_link().ok(); // a failure here is retried on the first tick
        let generation = {
            let mut s = self.inner.watch.state();
            s.on_change = Some(Arc::from(on_change));
            s.cursor = link;
            s.generation
        };
        let weak: Weak<Inner> = Arc::downgrade(&self.inner);
        let poller = Poller::start(self.poll_interval, false, move || {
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

impl SyncKeyFileStorage for OneDriveTransport {
    fn read_key_file(&self) -> Result<Option<Vec<u8>>, SyncError> {
        self.inner.read(KEY_PATH)
    }

    fn write_key_file(&self, data: &[u8]) -> Result<(), SyncError> {
        self.inner.write(data, KEY_PATH)
    }
}

impl Drop for OneDriveTransport {
    fn drop(&mut self) {
        self.inner.watch.stop();
    }
}
