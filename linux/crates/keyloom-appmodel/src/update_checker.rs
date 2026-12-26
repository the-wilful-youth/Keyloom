//! Verified updates (port of `UpdateChecker.swift`; trust model in `macos/docs/development/updates.md` and
//! `crates/keyloom-update/README.md`). Network access happens only in `check()` and `download()`: on a click, or once
//! a day from `check_if_due()` unless turned off. Installing is `UpdateInstaller`'s job, only on a click.
//!
//! Threading: the threading pattern of `sync_coordinator` (plain main-thread struct, `set_waker` + `pump`). `check`
//! and `download` run on a worker thread; the state changes to `Checking` / `Downloading` at once and to the result
//! when the main loop pumps. Linux differences: releases are `linux-v…` tags, the artifact is the package for this
//! architecture and install format (`.deb`, `.rpm` or the tarball), and "needs a newer macOS" becomes "no package for
//! this system" (`Unsupported`).

use std::collections::BTreeMap;
use std::io::Read;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use keyloom_core::Paths;
use keyloom_core::model::iso8601;
use keyloom_update::{
    Arch, Channel, CheckError, Decision, Found, PackageFormat, ReleaseError, SemanticVersion,
    UpdateError, UpdateManifest, UpdateRecord, UpdateVerifier,
};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::sync_coordinator::Waker;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateState {
    Idle,
    Checking,
    /// The bundled public key is the placeholder (or invalid): updates can't be verified in this build.
    Unverifiable,
    UpToDate(String),
    Available {
        version: String,
        notes: String,
    },
    /// Newer, but the release has no package for this architecture and install format (macOS: needs a newer macOS).
    Unsupported {
        version: String,
        reason: String,
    },
    Downloading,
    /// Verified package, ready to install or show.
    Downloaded(PathBuf),
    Failed(String),
}

/// Fetches the bytes at a URL (release list pages, manifest, signature). Injected so tests never touch the network.
pub type Fetcher = Arc<dyn Fn(&Url) -> Result<Vec<u8>, ReleaseError> + Send + Sync>;
/// Test seam: returns a local file holding the artifact. None (default) streams it from the network.
pub type Downloader = Arc<dyn Fn(&Url) -> Result<PathBuf, UpdateError> + Send + Sync>;

/// What the checker keeps between launches (macOS: UserDefaults keys), in `$XDG_CONFIG_HOME/keyloom/updates.json`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct UpdatePreferences {
    /// Default on: check once a day in the background (Settings → About).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub automatic_checks: Option<bool>,
    /// Default off (on for a prerelease build): also offer prereleases. No UI; edit the file.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub include_prereleases: Option<bool>,
    /// The last check that reached the network, manual or automatic.
    #[serde(with = "iso8601::option", skip_serializing_if = "Option::is_none")]
    pub last_check: Option<DateTime<Utc>>,
    /// Replay/freeze floor per channel (`updateLastAcceptedManifest` on macOS).
    pub last_accepted_manifest: BTreeMap<Channel, UpdateRecord>,
}

impl UpdatePreferences {
    const MAX_BYTES: u64 = 65_536;

    pub fn path(paths: &Paths) -> PathBuf {
        paths.config.join("updates.json")
    }

    /// Missing or unreadable: defaults (a broken file must not stop update checks).
    pub fn load(path: &Path) -> Self {
        std::fs::File::open(path)
            .ok()
            .and_then(|f| {
                let mut data = Vec::new();
                f.take(Self::MAX_BYTES).read_to_end(&mut data).ok()?;
                serde_json::from_slice(&data).ok()
            })
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let data = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
        keyloom_storage::OwnerOnlyFile::write(&data, path)
            .map_err(|e| std::io::Error::other(e.to_string()))
    }
}

enum Msg {
    Checked(Box<Result<Option<Found>, CheckError>>),
    Downloaded(Result<PathBuf, CheckError>),
}

type DueDone = Box<dyn FnOnce(&mut UpdateChecker, bool)>;

pub struct UpdateChecker {
    state: UpdateState,
    public_key_file: Option<String>,
    current_version: String,
    arch: Arch,
    format: PackageFormat,
    preferences_path: PathBuf,
    now: Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>,
    fetch: Fetcher,
    downloader: Option<Downloader>,
    manifest: Option<UpdateManifest>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    waker: Waker,
    working: bool,
    cancelled: Arc<AtomicBool>,
    due: Option<DueDone>,
    on_change: Option<Box<dyn FnMut()>>,
}

impl UpdateChecker {
    pub const RELEASES_PAGE: &'static str = keyloom_update::RELEASES_PAGE;
    pub const CHECK_INTERVAL: Duration = Duration::from_secs(24 * 3600);

    /// The app's checker: bundled key, this build's version, the install format this copy came from.
    pub fn system() -> Self {
        UpdateChecker::new(
            Some(keyloom_update::BUNDLED_PUBLIC_KEY_FILE.to_string()),
            env!("CARGO_PKG_VERSION"),
            crate::update_installer::UpdateInstaller::installed_format(
                Path::new(crate::update_installer::UpdateInstaller::TARBALL_MARKER),
                keyloom_update::command_exists,
            ),
            UpdatePreferences::path(&Paths::resolve()),
        )
    }

    /// `public_key_file`: the contents of `update-public-key.txt` (compiled in, never read from the user's files).
    pub fn new(
        public_key_file: Option<String>,
        current_version: &str,
        format: PackageFormat,
        preferences_path: PathBuf,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        UpdateChecker {
            state: UpdateState::Idle,
            public_key_file,
            current_version: current_version.into(),
            arch: Arch::current(),
            format,
            preferences_path,
            now: Arc::new(Utc::now),
            fetch: Arc::new(ureq_fetch),
            downloader: None,
            manifest: None,
            tx,
            rx,
            waker: Arc::new(|| {}),
            working: false,
            cancelled: Arc::new(AtomicBool::new(false)),
            due: None,
            on_change: None,
        }
    }

    pub fn with_fetcher(mut self, fetch: Fetcher) -> Self {
        self.fetch = fetch;
        self
    }

    pub fn with_downloader(mut self, download: Downloader) -> Self {
        self.downloader = Some(download);
        self
    }

    pub fn with_clock(mut self, now: impl Fn() -> DateTime<Utc> + Send + Sync + 'static) -> Self {
        self.now = Arc::new(now);
        self
    }

    pub fn with_arch(mut self, arch: Arch) -> Self {
        self.arch = arch;
        self
    }

    pub fn set_waker(&mut self, waker: Waker) {
        self.waker = waker;
    }

    pub fn set_on_change(&mut self, f: impl FnMut() + 'static) {
        self.on_change = Some(Box::new(f));
    }

    pub fn state(&self) -> &UpdateState {
        &self.state
    }

    pub fn package_format(&self) -> PackageFormat {
        self.format
    }

    fn set_state(&mut self, state: UpdateState) {
        self.state = state;
        if let Some(f) = self.on_change.as_mut() {
            f();
        }
    }

    pub fn preferences(&self) -> UpdatePreferences {
        UpdatePreferences::load(&self.preferences_path)
    }

    fn save_preferences(&self, p: &UpdatePreferences) {
        let _ = p.save(&self.preferences_path);
    }

    /// Settings → About "Check for updates automatically" (default on).
    pub fn automatic_checks(&self) -> bool {
        self.preferences().automatic_checks.unwrap_or(true)
    }

    pub fn set_automatic_checks(&mut self, on: bool) {
        let mut p = self.preferences();
        p.automatic_checks = Some(on);
        self.save_preferences(&p);
    }

    /// The user's setting if set; otherwise on when the running build is itself a prerelease (beta.1 → beta.2).
    pub fn include_prereleases(&self) -> bool {
        self.preferences().include_prereleases.unwrap_or_else(|| {
            SemanticVersion::parse(&self.current_version).is_ok_and(|v| v.is_prerelease())
        })
    }

    fn verifier(&self) -> Option<UpdateVerifier> {
        self.public_key_file
            .as_deref()
            .and_then(|k| UpdateVerifier::from_public_key_file(k).ok())
    }

    fn send(&self) -> (Sender<Msg>, Waker) {
        (self.tx.clone(), self.waker.clone())
    }

    pub fn check(&mut self) {
        if matches!(self.state, UpdateState::Checking | UpdateState::Downloading) {
            return;
        }
        let Some(verifier) = self.verifier() else {
            return self.set_state(UpdateState::Unverifiable); // no network at all without a key
        };
        let mut prefs = self.preferences();
        let now = (self.now)();
        prefs.last_check = Some(now);
        self.save_preferences(&prefs);
        let (current, include, floor, fetch) = (
            self.current_version.clone(),
            self.include_prereleases(),
            prefs.last_accepted_manifest,
            self.fetch.clone(),
        );
        self.working = true;
        self.set_state(UpdateState::Checking);
        let (tx, wake) = self.send();
        std::thread::spawn(move || {
            let r =
                keyloom_update::check(&verifier, &current, include, &floor, now, &mut |u| fetch(u));
            let _ = tx.send(Msg::Checked(Box::new(r)));
            wake();
        });
    }

    fn checked(&mut self, result: Result<Option<Found>, CheckError>) {
        self.working = false;
        let next = match result {
            Err(e) => UpdateState::Failed(keyloom_update::describe(&e)),
            Ok(None) => UpdateState::UpToDate(self.current_version.clone()),
            Ok(Some(found)) => {
                if let Some((channel, record)) = found.record {
                    let mut p = self.preferences();
                    p.last_accepted_manifest.insert(channel, record);
                    self.save_preferences(&p);
                }
                let m = found.manifest;
                if found.decision != Decision::Offer {
                    UpdateState::UpToDate(self.current_version.clone())
                } else if m.artifact(self.arch, self.format).is_none() {
                    UpdateState::Unsupported {
                        reason: format!(
                            "Keyloom {} has no {} package for {}.",
                            m.version, self.format, self.arch
                        ),
                        version: m.version,
                    }
                } else {
                    let state = UpdateState::Available {
                        version: m.version.clone(),
                        notes: m.release_notes.clone(),
                    };
                    self.manifest = Some(m);
                    state
                }
            }
        };
        self.set_state(next);
        if self.due.is_some() {
            if matches!(self.state, UpdateState::Available { .. }) {
                self.download();
            }
            if !self.working {
                self.finish_due();
            }
        }
    }

    /// The daily background check: when automatic checks are on, nothing is in progress and the last check is a day
    /// old, checks and downloads a found update quietly. `done` gets true when a verified update is ready to install;
    /// otherwise the state is back to idle (failures stay silent, the next day tries again).
    pub fn check_if_due(&mut self, done: impl FnOnce(&mut UpdateChecker, bool) + 'static) {
        if !self.automatic_checks() || self.state != UpdateState::Idle || self.due.is_some() {
            return done(self, false);
        }
        if let Some(last) = self.preferences().last_check {
            let now = (self.now)();
            let interval = chrono::Duration::from_std(Self::CHECK_INTERVAL).unwrap_or_default();
            if now - last < interval && last <= now {
                return done(self, false); // a clock set back doesn't block checks forever
            }
        }
        self.due = Some(Box::new(done));
        self.check();
        if !self.working {
            self.finish_due(); // refused at once (no key)
        }
    }

    fn finish_due(&mut self) {
        let Some(done) = self.due.take() else {
            return;
        };
        let ready = matches!(self.state, UpdateState::Downloaded(_));
        if !ready {
            self.reset();
        }
        done(self, ready);
    }

    /// Version and release notes of the update found by the last `check()` (None after `reset()`).
    pub fn offered(&self) -> Option<(String, String)> {
        self.manifest
            .as_ref()
            .map(|m| (m.version.clone(), m.release_notes.clone()))
    }

    /// Streams the package of the verified manifest into a private directory, aborting once it exceeds the signed
    /// size, then checks size and SHA-256. Any failure, cancellation included, deletes the directory.
    pub fn download(&mut self) {
        let (UpdateState::Available { .. }, Some(manifest), Some(verifier)) =
            (&self.state, self.manifest.clone(), self.verifier())
        else {
            return;
        };
        let Some(artifact) = manifest.artifact(self.arch, self.format).cloned() else {
            return;
        };
        self.cancelled.store(false, Ordering::SeqCst);
        let (format, arch, downloader, cancelled) = (
            self.format,
            self.arch,
            self.downloader.clone(),
            self.cancelled.clone(),
        );
        self.working = true;
        self.set_state(UpdateState::Downloading);
        let (tx, wake) = self.send();
        std::thread::spawn(move || {
            let dir = std::env::temp_dir().join(format!("Keyloom-update-{}", uuid::Uuid::new_v4()));
            let result = (|| -> Result<PathBuf, CheckError> {
                std::fs::DirBuilder::new()
                    .mode(0o700)
                    .recursive(true)
                    .create(&dir)
                    .map_err(UpdateError::from)?;
                // Named from the validated version, never from the URL's last path component.
                let version = SemanticVersion::parse(&manifest.version)?;
                let file = dir.join(format!("keyloom-{version}-{arch}.{format}"));
                let is_cancelled = || cancelled.load(Ordering::SeqCst);
                match downloader {
                    Some(download) => {
                        let local = download(&artifact.url)?;
                        let body = std::fs::File::open(&local).map_err(UpdateError::from);
                        let r = body.and_then(|b| {
                            verifier.receive_artifact(b, &file, &artifact, &is_cancelled)
                        });
                        let _ = std::fs::remove_file(&local);
                        r?;
                    }
                    None => {
                        let body = ureq_get(&artifact.url)?;
                        verifier.receive_artifact(body, &file, &artifact, &is_cancelled)?;
                    }
                }
                Ok(file)
            })();
            if result.is_err() {
                let _ = std::fs::remove_dir_all(&dir);
            }
            let _ = tx.send(Msg::Downloaded(result));
            wake();
        });
    }

    /// Stops a running download (it ends as `Failed("The download was cancelled.")`).
    pub fn cancel_download(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }

    fn downloaded(&mut self, result: Result<PathBuf, CheckError>) {
        self.working = false;
        self.set_state(match result {
            Ok(file) => UpdateState::Downloaded(file),
            Err(e) => UpdateState::Failed(keyloom_update::describe(&e)),
        });
        self.finish_due();
    }

    pub fn reset(&mut self) {
        self.manifest = None;
        self.set_state(UpdateState::Idle);
    }

    /// Applies finished work (call from the main loop when woken). True when anything was handled.
    pub fn pump(&mut self) -> bool {
        let mut any = false;
        while let Ok(msg) = self.rx.try_recv() {
            any = true;
            self.handle(msg);
        }
        any
    }

    fn handle(&mut self, msg: Msg) {
        match msg {
            Msg::Checked(r) => self.checked(*r),
            Msg::Downloaded(r) => self.downloaded(r),
        }
    }

    /// Blocks until no check or download is running (tests; never on the GTK main loop).
    pub fn wait_until_idle(&mut self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        while self.working {
            match self
                .rx
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            {
                Ok(msg) => self.handle(msg),
                Err(_) => return false,
            }
        }
        true
    }
}

fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::AgentBuilder::new()
            .https_only(true)
            .timeout_connect(Duration::from_secs(30))
            .timeout_read(Duration::from_secs(60))
            .user_agent(concat!("Keyloom/", env!("CARGO_PKG_VERSION")))
            .build()
    })
}

fn ureq_get(url: &Url) -> Result<Box<dyn Read + Send + Sync>, ReleaseError> {
    match agent()
        .get(url.as_str())
        .set(
            "Accept",
            "application/vnd.github+json, application/octet-stream",
        )
        .call()
    {
        Ok(r) if r.status() == 200 => Ok(r.into_reader()),
        Ok(r) => Err(ReleaseError::Http(r.status())),
        Err(ureq::Error::Status(code, _)) => Err(ReleaseError::Http(code)),
        Err(ureq::Error::Transport(t)) => Err(ReleaseError::Transport(t.to_string())),
    }
}

/// The real fetcher (ureq + rustls, HTTPS only): release list pages, manifest and signature, read up to one byte past
/// the 1 MiB cap so the callers' size checks reject an oversized body without buffering it.
pub fn ureq_fetch(url: &Url) -> Result<Vec<u8>, ReleaseError> {
    let body = ureq_get(url)?;
    let mut data = Vec::new();
    body.take(keyloom_update::MAX_MANIFEST_BYTES as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|e| ReleaseError::Transport(e.to_string()))?;
    Ok(data)
}
