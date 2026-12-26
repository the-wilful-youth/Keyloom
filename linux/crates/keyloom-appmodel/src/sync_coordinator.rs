//! Runs sync in the app, never in the agent (port of `SyncCoordinator.swift`): folder sync and Google Drive / OneDrive
//! sign-in sync, with the sync password flows (connect, unlock, change password, remove device, disable), conflicts
//! and status.
//!
//! # Threading pattern (shared by `AgentMonitor` and `UpdateChecker`)
//!
//! The model is a plain struct owned by the GTK main thread (Swift: `@MainActor @Observable`). Blocking work (sync
//! runs, PBKDF2, network, key operations) runs on one serial worker thread (`SerialQueue`, Swift's `DispatchQueue`), at
//! most one run active plus one pending. Workers never touch the model: they send a message on a channel and call the
//! `Waker`. The GTK layer installs a waker that schedules `pump()` on its main loop (for example an `async-channel`
//! whose receiver loop calls `model.borrow_mut().pump()`); `pump` applies the results and calls the change observer
//! (`set_on_change`). Actions that finish later take a `done` callback, called on the main thread from `pump` (or
//! immediately when the action is refused up front). The observer runs while the model is borrowed: it should only
//! schedule a UI refresh, never borrow the model itself. Tests call `wait_until_idle`.
//!
//! Triggers: launch (`activate`), Sync Now (`request_sync`), location-watcher events (folder: inotify; providers: the
//! transport's 30 s poll) and local writes (one-shot debounce, no repeating timer). Local writes: macOS hears a shared
//! notification; Linux has none, so the coordinator watches the database directory for writes by other processes (the
//! CLI) and the app reports its own writes with `local_change_notified`. Nothing syncs while the app is quit.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use keyloom_cloud::CloudProviderKind;
use keyloom_core::{Paths, ValidationError};
use keyloom_storage::{
    ChangeNotification, FileStamp, SnippetStore, StoreError, SyncConflict, SyncConflictResolution,
    SyncPeer, SyncRecord, SyncRecordKind, TestIsolation, payload,
};
use keyloom_sync::{
    FileKeyStore, FolderTransport, InMemoryKeyStore, SyncEngine, SyncError, SyncKeyStore,
    SyncKeyring, SyncLimits, SyncPassword, SyncSettings, SyncTransport, system_key_store,
};

use crate::cloud_sync::{CloudSync, SyncLocation, into_transport};
use crate::user_message::UserMessage;

/// Wakes the GTK main loop so it calls the model's `pump()`. Called from worker threads.
pub type Waker = Arc<dyn Fn() + Send + Sync>;

type Job = Box<dyn FnOnce() + Send>;

/// A serial background queue: jobs run one at a time, in the order queued, on one thread.
pub struct SerialQueue {
    jobs: Mutex<Option<Sender<Job>>>,
}

impl SerialQueue {
    pub fn new(name: &str) -> Self {
        let (tx, rx) = mpsc::channel::<Job>();
        let spawned = thread::Builder::new().name(name.into()).spawn(move || {
            for job in rx {
                job();
            }
        });
        SerialQueue {
            jobs: Mutex::new(spawned.ok().map(|_| tx)),
        }
    }

    /// Queues `job`; it runs after every job queued before it. Dropped if the thread couldn't be created.
    pub fn run(&self, job: impl FnOnce() + Send + 'static) {
        if let Some(tx) = &*self.jobs.lock().unwrap_or_else(|p| p.into_inner()) {
            let _ = tx.send(Box::new(job));
        }
    }
}

/// What one `sync_once()` did, in app terms.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncSummary {
    pub pushed: usize,
    pub applied: usize,
    pub conflicts: usize,
    pub issues: Vec<String>,
    pub has_more: bool,
}

/// One sync run's worth of work, created per trigger on the sync queue (owns its own database connection).
pub trait SyncRunner {
    fn run_once(&self) -> Result<SyncSummary, SyncError>;
    fn rotate_key(&self) -> Result<String, SyncError>;
    fn remove_device(&self, device_id: &str) -> Result<String, SyncError>;
}

impl SyncRunner for SyncEngine<SnippetStore> {
    fn run_once(&self) -> Result<SyncSummary, SyncError> {
        let r = self.sync_once()?;
        Ok(SyncSummary {
            pushed: r.pushed_records,
            applied: r.applied,
            conflicts: r.conflicts.len(),
            issues: r
                .issues
                .iter()
                .map(|i| match &i.device_id {
                    Some(d) => format!("{d}: {}", i.error),
                    None => i.error.to_string(),
                })
                .collect(),
            has_more: r.has_more,
        })
    }
    fn rotate_key(&self) -> Result<String, SyncError> {
        SyncEngine::rotate_key(self)
    }
    fn remove_device(&self, device_id: &str) -> Result<String, SyncError> {
        SyncEngine::remove_device(self, device_id)
    }
}

/// A conflict as the resolution sheet shows it: both sides decoded from their payloads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictItem {
    pub id: uuid::Uuid,
    pub kind: SyncRecordKind,
    pub local: Option<ConflictSide>,
    pub remote: ConflictSide,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictSide {
    pub title: String,
    pub lines: Vec<String>,
    pub deleted: bool,
    pub device: String,
    pub modified_at: DateTime<Utc>,
}

impl ConflictItem {
    pub fn new(c: &SyncConflict, device_names: &HashMap<String, String>) -> Self {
        ConflictItem {
            id: c.id,
            kind: c.kind,
            local: c.local.as_ref().map(|r| Self::side(r, device_names)),
            remote: Self::side(&c.remote, device_names),
        }
    }

    /// Keep Both exists for snippets only (it adds a disabled `conflict-…` copy of the remote version).
    pub fn can_keep_both(&self) -> bool {
        self.kind == SyncRecordKind::Snippet && !self.remote.deleted
    }

    fn side(r: &SyncRecord, names: &HashMap<String, String>) -> ConflictSide {
        let side = |title: String, lines: Vec<String>, deleted: bool| ConflictSide {
            title,
            lines,
            deleted,
            device: names.get(&r.device_id).unwrap_or(&r.device_id).clone(),
            modified_at: r.modified_at,
        };
        let payload_bytes = match (&r.payload, r.deleted) {
            (Some(p), false) => p,
            _ => return side(r.id.clone(), vec!["Deleted".into()], true),
        };
        match r.kind {
            SyncRecordKind::Snippet => {
                if let Ok((s, _)) = payload::decode_snippet(payload_bytes) {
                    let lines = vec![
                        format!("Name: {}", s.name),
                        if s.is_template {
                            "Template"
                        } else {
                            "Plain text"
                        }
                        .into(),
                        if s.enabled { "Enabled" } else { "Disabled" }.into(),
                        s.content,
                    ];
                    return side(s.shortcut, lines, false);
                }
            }
            SyncRecordKind::Folder => {
                if let Ok(f) = payload::decode_folder(payload_bytes) {
                    return side(f.name, Vec::new(), false);
                }
            }
            SyncRecordKind::Variable => {
                if let Ok((name, value, sensitive)) = payload::decode_variable(payload_bytes) {
                    let shown = if sensitive == Some(true) {
                        "••••••".into()
                    } else {
                        value
                    };
                    return side(name, vec![format!("Value: {shown}")], false);
                }
            }
        }
        side(r.id.clone(), vec!["(unreadable)".into()], false)
    }
}

/// Why a sync action failed: the input or state (Swift `ValidationError`) or sync itself (`SyncError`, e.g.
/// `WrongPassword`, `PasswordTooShort`). `Display` is the message for the UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncActionError {
    Validation(ValidationError),
    Sync(SyncError),
}

impl std::fmt::Display for SyncActionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SyncActionError::Validation(e) => write!(f, "{e}"),
            SyncActionError::Sync(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for SyncActionError {}

impl From<SyncError> for SyncActionError {
    fn from(e: SyncError) -> Self {
        SyncActionError::Sync(e)
    }
}

impl From<ValidationError> for SyncActionError {
    fn from(e: ValidationError) -> Self {
        SyncActionError::Validation(e)
    }
}

fn invalid(message: impl Into<String>) -> SyncActionError {
    SyncActionError::Validation(ValidationError(message.into()))
}

pub type RunnerFactory = Arc<
    dyn Fn(&SyncSettings, &Path, Arc<dyn SyncKeyStore>) -> Result<Box<dyn SyncRunner>, SyncError>
        + Send
        + Sync,
>;
/// Folder sync: the location for a folder (None: Keyloom can't use it).
pub type WatcherFactory = Arc<dyn Fn(&Path) -> Option<Box<dyn SyncLocation>> + Send + Sync>;
/// Sign-in sync: the provider's location, which also polls it for changes (None: unreachable).
pub type CloudWatcherFactory =
    Arc<dyn Fn(&SyncSettings) -> Option<Box<dyn SyncLocation>> + Send + Sync>;
/// Result of an action: `Ok(true)` means "joined an existing group" (connect only).
type Barrier = Box<dyn FnOnce(&mut SyncCoordinator)>;
pub type ActionDone = Box<dyn FnOnce(&mut SyncCoordinator, Result<bool, SyncActionError>)>;

enum OpOutput {
    Connected {
        settings: SyncSettings,
        device_name: String,
        keyring: Box<SyncKeyring>,
        joined: bool,
    },
    Unlocked,
    PasswordChanged,
    DeviceRemoved,
}

enum Msg {
    RunFinished {
        summary: SyncSummary,
        failure: Option<String>,
        locked: bool,
    },
    Op {
        id: u64,
        result: Result<OpOutput, SyncActionError>,
    },
    Barrier(u64),
    Debounced(u64),
    LocationChanged,
    DatabaseChanged,
}

/// Sync configuration that maintenance must not change: `sync.json` (next to the database, never part of a backup)
/// and the sync key itself (a digest, so a replaced key is a change, not just a missing one).
#[derive(Debug, Clone, PartialEq, Eq)]
struct SyncIdentity {
    enabled: bool,
    folder: Option<String>,
    key_digest: Option<[u8; 32]>,
}

pub struct SyncCoordinator {
    settings: Option<SyncSettings>,
    is_running: bool,
    conflicts: Vec<ConflictItem>,
    peers: Vec<SyncPeer>,
    device_name: String,
    device_id: String,
    has_key: bool,
    has_password: bool,
    needs_password: bool,
    /// Problems with an action (setup, join, resolve…); run errors are in `settings().last_error`.
    pub error: Option<String>,
    run_count: usize,
    last_summary: Option<SyncSummary>,

    store_path: PathBuf,
    keys: Arc<dyn SyncKeyStore>,
    make_runner: RunnerFactory,
    make_watcher: WatcherFactory,
    make_cloud_watcher: CloudWatcherFactory,
    sign_out: Box<dyn Fn(CloudProviderKind)>,
    notifies: bool,
    queue: SerialQueue,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    waker: Waker,
    pending: bool,
    watcher: Option<Box<dyn SyncLocation>>,
    watched_folder: Option<String>,
    debounce: u64,
    database_watcher: Option<FolderTransport>,
    database_stamp: Option<(Option<FileStamp>, Option<FileStamp>)>,
    seen_sequence: i64,
    ignore_changes_until: DateTime<Utc>,
    sequence_at_ignore: i64,
    now: Box<dyn Fn() -> DateTime<Utc>>,
    /// PBKDF2 rounds for a new password; tests lower it.
    pub password_iterations: u32,
    maintaining_database: bool,
    baseline: Option<SyncIdentity>,
    ops: HashMap<u64, ActionDone>,
    barriers: HashMap<u64, Barrier>,
    next_id: u64,
    on_change: Option<Box<dyn FnMut()>>,
    on_data_changed: Option<Box<dyn FnMut()>>,
}

impl SyncCoordinator {
    pub const MAX_RUNS_PER_TRIGGER: usize = 20;
    pub const MINIMUM_PASSWORD_LENGTH: usize = SyncPassword::MINIMUM_LENGTH;
    pub const WRITE_DEBOUNCE: Duration = Duration::from_secs(3);
    pub const WATCHER_DEBOUNCE: Duration = Duration::from_secs(1);
    pub const CONFIGURATION_CHANGED_MESSAGE: &'static str = "Sync is paused because its settings changed while Keyloom was replacing its data. Check Settings → Sync, then choose Sync Now.";
    /// How this device is labelled among its peers in the conflict sheet (macOS: "This Mac").
    pub const THIS_DEVICE: &'static str = "This computer";
    /// Device name when the user leaves it empty (macOS: "Mac").
    pub const DEFAULT_DEVICE_NAME: &'static str = "Linux";

    /// The app's coordinator: the default database, the system key store, real engines and transports.
    pub fn system() -> Self {
        SyncCoordinator::new(
            SnippetStore::default_path(),
            Self::default_keys(TestIsolation::is_active(), &Paths::resolve()),
        )
    }

    /// Real engine and transports; replace them with the `with_*` methods (tests).
    pub fn new(store_path: impl Into<PathBuf>, keys: Arc<dyn SyncKeyStore>) -> Self {
        let (tx, rx) = mpsc::channel();
        SyncCoordinator {
            settings: None,
            is_running: false,
            conflicts: Vec::new(),
            peers: Vec::new(),
            device_name: String::new(),
            device_id: String::new(),
            has_key: false,
            has_password: false,
            needs_password: false,
            error: None,
            run_count: 0,
            last_summary: None,
            store_path: store_path.into(),
            keys,
            make_runner: Arc::new(Self::engine),
            make_watcher: Arc::new(|folder: &Path| {
                Some(Box::new(FolderTransport::new(folder)) as Box<dyn SyncLocation>)
            }),
            make_cloud_watcher: Arc::new(|s: &SyncSettings| CloudSync::shared().location(s).ok()),
            sign_out: Box::new(|kind| {
                let _ = CloudSync::shared().sign_out(kind);
            }),
            notifies: true,
            queue: SerialQueue::new("keyloom-sync"),
            tx,
            rx,
            waker: Arc::new(|| {}),
            pending: false,
            watcher: None,
            watched_folder: None,
            debounce: 0,
            database_watcher: None,
            database_stamp: None,
            seen_sequence: 0,
            ignore_changes_until: DateTime::<Utc>::MIN_UTC,
            sequence_at_ignore: 0,
            now: Box::new(Utc::now),
            password_iterations: SyncPassword::DEFAULT_ITERATIONS,
            maintaining_database: false,
            baseline: None,
            ops: HashMap::new(),
            barriers: HashMap::new(),
            next_id: 0,
            on_change: None,
            on_data_changed: None,
        }
    }

    pub fn with_runner(mut self, f: RunnerFactory) -> Self {
        self.make_runner = f;
        self
    }

    pub fn with_watcher(mut self, f: WatcherFactory) -> Self {
        self.make_watcher = f;
        self
    }

    pub fn with_cloud_watcher(mut self, f: CloudWatcherFactory) -> Self {
        self.make_cloud_watcher = f;
        self
    }

    /// Forgets a provider sign-in on this computer; injected so tests never touch the Secret Service.
    pub fn with_sign_out(mut self, f: impl Fn(CloudProviderKind) + 'static) -> Self {
        self.sign_out = Box::new(f);
        self
    }

    /// False in tests: no change notifications to the agent, no database watching.
    pub fn with_notifies(mut self, notifies: bool) -> Self {
        self.notifies = notifies;
        self
    }

    /// Clock for the 1 s echo quiet window (tests fix it so slow runners can't expire it).
    pub fn with_clock(mut self, now: impl Fn() -> DateTime<Utc> + 'static) -> Self {
        self.now = Box::new(now);
        self
    }

    pub fn set_waker(&mut self, waker: Waker) {
        self.waker = waker;
    }

    /// Called after every state change applied on the main thread.
    pub fn set_on_change(&mut self, f: impl FnMut() + 'static) {
        self.on_change = Some(Box::new(f));
    }

    /// Called when a run applied remote changes or conflicts: open windows reload (the agent is notified too).
    pub fn set_on_data_changed(&mut self, f: impl FnMut() + 'static) {
        self.on_data_changed = Some(Box::new(f));
    }

    /// A test-isolated process keeps its sync key in memory: the real Secret Service item is never read, written or
    /// deleted (`keyloom_core::isolation::sync_key_store`).
    pub fn default_keys(is_test_isolated: bool, paths: &Paths) -> Arc<dyn SyncKeyStore> {
        use keyloom_core::isolation::{SyncKeyStoreKind, sync_key_store};
        match sync_key_store(false, is_test_isolated) {
            SyncKeyStoreKind::Memory => Arc::new(InMemoryKeyStore::new(None)),
            SyncKeyStoreKind::File => Arc::new(FileKeyStore::in_secrets(paths)),
            SyncKeyStoreKind::SecretService => Arc::from(system_key_store(paths).0),
        }
    }

    /// The real runner: the store (released and closed with the runner after the run) and the configured location.
    pub fn engine(
        settings: &SyncSettings,
        store_path: &Path,
        keys: Arc<dyn SyncKeyStore>,
    ) -> Result<Box<dyn SyncRunner>, SyncError> {
        let store =
            SnippetStore::open(store_path).map_err(|e| SyncError::Database(e.to_string()))?;
        let transport = match settings.provider {
            None => Arc::new(FolderTransport::new(&settings.folder)),
            Some(_) => into_transport(CloudSync::shared().location(settings)?),
        };
        let name = store
            .sync_device_name()
            .map_err(|e| SyncError::Database(e.to_string()))?
            .unwrap_or_else(|| Self::DEFAULT_DEVICE_NAME.into());
        Ok(Box::new(SyncEngine::new(
            store,
            transport,
            keys,
            &name,
            SyncLimits::default(),
        )))
    }

    // MARK: state

    pub fn settings(&self) -> Option<&SyncSettings> {
        self.settings.as_ref()
    }
    pub fn is_enabled(&self) -> bool {
        self.settings.as_ref().is_some_and(|s| s.enabled)
    }
    pub fn is_running(&self) -> bool {
        self.is_running
    }
    pub fn conflicts(&self) -> &[ConflictItem] {
        &self.conflicts
    }
    pub fn peers(&self) -> &[SyncPeer] {
        &self.peers
    }
    pub fn device_name(&self) -> &str {
        &self.device_name
    }
    pub fn device_id(&self) -> &str {
        &self.device_id
    }
    pub fn has_key(&self) -> bool {
        self.has_key
    }
    /// False for a group set up before sync passwords: Settings offers to set one.
    pub fn has_password(&self) -> bool {
        self.has_password
    }
    /// The password was changed on another device; runs fail until it is entered here.
    pub fn needs_password(&self) -> bool {
        self.needs_password
    }
    pub fn run_count(&self) -> usize {
        self.run_count
    }
    pub fn last_summary(&self) -> Option<&SyncSummary> {
        self.last_summary.as_ref()
    }
    /// The location (`SyncSettings::location`) being watched, if any.
    pub fn watched_folder(&self) -> Option<&str> {
        self.watched_folder.as_deref()
    }
    /// "Google Drive (a@example.com)" or the folder path, for Settings and the sidebar.
    pub fn location_name(&self) -> Option<String> {
        let s = self.settings.as_ref()?;
        CloudSync::display_name(s).or_else(|| Some(s.folder.clone()))
    }

    fn changed(&mut self) {
        if let Some(f) = self.on_change.as_mut() {
            f();
        }
    }

    fn sender(&self) -> (Sender<Msg>, Waker) {
        (self.tx.clone(), self.waker.clone())
    }

    // MARK: lifecycle

    /// App launch: load settings, and if sync is on, watch the location and run once.
    pub fn activate(&mut self) {
        self.refresh();
        if !self.is_enabled() {
            return;
        }
        self.start_watching();
        self.request_sync();
    }

    pub fn refresh(&mut self) {
        if self.maintaining_database {
            return;
        }
        match SyncSettings::load(&self.store_path) {
            Ok(s) => self.settings = s,
            Err(e) => self.error = Some(UserMessage::text(&e)),
        }
        let keyring = self.keys.load().ok().flatten();
        self.has_key = keyring.is_some();
        self.has_password = keyring.as_ref().is_some_and(|k| k.has_password());
        if let Ok(mut store) = SnippetStore::open(&self.store_path) {
            self.device_id = store.sync_device_id().to_string();
            self.device_name = store.sync_device_name().ok().flatten().unwrap_or_default();
            self.peers = store.peers().unwrap_or_default();
            let mut names: HashMap<String, String> = HashMap::new();
            for p in &self.peers {
                names
                    .entry(p.device_id.clone())
                    .or_insert_with(|| p.name.clone());
            }
            names.insert(self.device_id.clone(), Self::THIS_DEVICE.into());
            self.conflicts = store
                .conflicts()
                .unwrap_or_default()
                .iter()
                .map(|c| ConflictItem::new(c, &names))
                .collect();
            store.close();
        }
        self.changed();
    }

    fn start_watching(&mut self) {
        let Some(s) = self.settings.clone() else {
            return;
        };
        if self.watcher.is_none() {
            let location = if s.provider.is_none() {
                (self.make_watcher)(Path::new(&s.folder))
            } else {
                (self.make_cloud_watcher)(&s)
            };
            if let Some(w) = location {
                let (tx, wake) = self.sender();
                match w.start_watching(Box::new(move || {
                    let _ = tx.send(Msg::LocationChanged);
                    wake();
                })) {
                    Ok(()) => {
                        self.watcher = Some(w);
                        self.watched_folder = Some(s.location());
                    }
                    Err(e) => self.error = Some(format!("Can't watch the sync folder: {e}")),
                }
            }
        }
        if self.notifies && self.database_watcher.is_none() {
            self.watch_database();
        }
    }

    /// Writes by other processes (the CLI) close the database files, which the directory watch reports. Every open
    /// closes them too, so events are filtered by the files' stamps and the local change journal.
    fn watch_database(&mut self) {
        let Some(dir) = self.store_path.parent() else {
            return;
        };
        // shortcut: FolderTransport's watcher doubles as a plain directory watch (it also arms the absent
        // keyloom-sync/ subfolders, which costs nothing); write a dedicated watcher if it ever needs file filters.
        let watch = FolderTransport::new(dir);
        let (tx, wake) = self.sender();
        if watch
            .start_watching(Box::new(move || {
                let _ = tx.send(Msg::DatabaseChanged);
                wake();
            }))
            .is_ok()
        {
            self.database_stamp = Some(self.database_files());
            self.seen_sequence = self.latest_local_sequence();
            self.database_watcher = Some(watch);
        }
    }

    fn database_files(&self) -> (Option<FileStamp>, Option<FileStamp>) {
        let mut wal = self.store_path.clone().into_os_string();
        wal.push("-wal");
        (
            SnippetStore::file_stamp(&self.store_path),
            SnippetStore::file_stamp(Path::new(&wal)),
        )
    }

    fn database_changed(&mut self) {
        let stamp = self.database_files();
        if self.database_stamp == Some(stamp) {
            return;
        }
        self.database_stamp = Some(stamp);
        let sequence = self.latest_local_sequence();
        if sequence != self.seen_sequence {
            self.seen_sequence = sequence;
            self.local_change_notified();
        }
    }

    fn stop_watching(&mut self) {
        if let Some(w) = self.watcher.take() {
            w.stop_watching();
        }
        self.watched_folder = None;
        self.debounce += 1;
        if let Some(w) = self.database_watcher.take() {
            w.stop_watching();
        }
        self.database_stamp = None;
    }

    /// A local write (app, CLI) or our own write after applying remote changes; true when a sync was scheduled.
    /// The app calls this after each of its own writes.
    pub fn local_change_notified(&mut self) -> bool {
        if (self.now)() <= self.ignore_changes_until
            && self.latest_local_sequence() <= self.sequence_at_ignore
        {
            return false;
        }
        self.schedule(Self::WRITE_DEBOUNCE);
        true
    }

    fn latest_local_sequence(&self) -> i64 {
        // Unreadable: sync rather than drop.
        let Ok(mut store) = SnippetStore::open(&self.store_path) else {
            return i64::MAX;
        };
        let seq = store.latest_local_sequence().unwrap_or(i64::MAX);
        store.close();
        seq
    }

    /// One-shot delay that restarts on each new event, so a burst becomes one request.
    fn schedule(&mut self, delay: Duration) {
        self.debounce += 1;
        let generation = self.debounce;
        let (tx, wake) = self.sender();
        thread::spawn(move || {
            thread::sleep(delay);
            let _ = tx.send(Msg::Debounced(generation));
            wake();
        });
    }

    // MARK: runs

    /// Sync Now and every trigger. While a run is active, further requests collapse into one pending run.
    pub fn request_sync(&mut self) {
        if self.maintaining_database {
            return;
        }
        if self.is_running {
            self.pending = true;
            return;
        }
        // The CLI may have disabled sync or moved it since we last looked: never run on stale settings.
        match SyncSettings::load(&self.store_path) {
            Ok(s) => self.settings = s,
            Err(e) => {
                self.error = Some(UserMessage::text(&e));
                self.changed();
                return;
            }
        }
        if let Some(watched) = self.watched_folder.clone() {
            if self
                .settings
                .as_ref()
                .is_none_or(|s| !s.enabled || s.location() != watched)
            {
                self.stop_watching();
            }
        }
        let Some(settings) = self.settings.clone().filter(|s| s.enabled) else {
            self.changed();
            return;
        };
        self.start_watching(); // no-op while already watching this location
        self.is_running = true;
        self.pending = false;
        let (store_path, keys, make_runner) = (
            self.store_path.clone(),
            self.keys.clone(),
            self.make_runner.clone(),
        );
        let (tx, wake) = self.sender();
        self.queue.run(move || {
            let mut total = SyncSummary::default();
            let mut failure = None;
            let mut locked = false;
            let result = make_runner(&settings, &store_path, keys).and_then(|runner| {
                let mut runs = 0;
                loop {
                    let r = runner.run_once()?;
                    runs += 1;
                    total.pushed += r.pushed;
                    total.applied += r.applied;
                    total.conflicts += r.conflicts;
                    total.issues.extend(r.issues);
                    total.has_more = r.has_more;
                    if !(total.has_more && runs < Self::MAX_RUNS_PER_TRIGGER) {
                        return Ok(());
                    }
                }
            });
            if let Err(e) = result {
                locked = e == SyncError::PasswordRequired;
                failure = Some(e.to_string());
            }
            let _ = tx.send(Msg::RunFinished {
                summary: total,
                failure,
                locked,
            });
            wake();
        });
        self.changed();
    }

    fn finish(&mut self, r: SyncSummary, failure: Option<String>, locked: bool) {
        self.last_summary = failure.is_none().then(|| r.clone());
        self.needs_password = locked;
        self.run_count += 1;
        let current = match SyncSettings::load(&self.store_path) {
            Ok(Some(s)) => Some(s),
            Ok(None) => self.settings.clone(),
            Err(_) => None,
        };
        if let Some(mut s) = current {
            let now = Utc::now();
            s.last_attempt = Some(now);
            s.last_error = failure.clone().or_else(|| r.issues.first().cloned());
            if failure.is_none() && r.issues.is_empty() {
                s.last_success = Some(now);
            }
            let _ = s.save(&self.store_path);
        }
        if r.applied > 0 || r.conflicts > 0 {
            self.sequence_at_ignore = self.latest_local_sequence();
            self.ignore_changes_until = (self.now)() + chrono::Duration::seconds(1);
            if self.notifies {
                thread::spawn(ChangeNotification::post); // the agent reloads
            }
            if let Some(f) = self.on_data_changed.as_mut() {
                f(); // open windows reload
            }
        }
        self.refresh();
        self.is_running = false;
        if self.pending && self.is_enabled() {
            self.request_sync();
            return;
        }
        self.changed();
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
            Msg::RunFinished {
                summary,
                failure,
                locked,
            } => self.finish(summary, failure, locked),
            Msg::Op { id, result } => self.op_finished(id, result),
            Msg::Barrier(id) => {
                if let Some(f) = self.barriers.remove(&id) {
                    f(self);
                }
            }
            Msg::Debounced(generation) => {
                if generation == self.debounce {
                    self.request_sync();
                }
            }
            Msg::LocationChanged => self.schedule(Self::WATCHER_DEBOUNCE),
            Msg::DatabaseChanged => self.database_changed(),
        }
    }

    /// Blocks until no run, action or barrier is outstanding (tests and teardown; never on the GTK main loop).
    /// False if that took longer than `timeout`.
    pub fn wait_until_idle(&mut self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        while self.is_running || !self.ops.is_empty() || !self.barriers.is_empty() {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.rx.recv_timeout(left) {
                Ok(msg) => self.handle(msg),
                Err(_) => return false,
            }
        }
        self.pump();
        true
    }

    /// Runs `f` on the main thread once every job queued so far on the sync queue has run.
    fn after_queue(&mut self, f: impl FnOnce(&mut SyncCoordinator) + 'static) {
        self.next_id += 1;
        let id = self.next_id;
        self.barriers.insert(id, Box::new(f));
        let (tx, wake) = self.sender();
        self.queue.run(move || {
            let _ = tx.send(Msg::Barrier(id));
            wake();
        });
    }

    // MARK: database maintenance

    fn current_key_digest(&self) -> Option<[u8; 32]> {
        self.keys
            .load()
            .ok()
            .flatten()
            .map(|k| k.comparison_digest())
    }

    pub fn is_maintaining_database(&self) -> bool {
        self.maintaining_database
    }

    /// Before the app replaces or removes the database:
    /// 1. record the current configuration;
    /// 2. stop watching and discard queued work (pending request, debounce, change events);
    /// 3. let in-flight runs and key operations finish (they use the same queue), then record the key they leave
    ///    behind (a merge or rotation by this process is not a change made during maintenance), then call `done`.
    ///
    /// New requests are refused until `end_database_maintenance`.
    pub fn begin_database_maintenance(
        &mut self,
        done: impl FnOnce(&mut SyncCoordinator) + 'static,
    ) {
        if !self.maintaining_database {
            self.refresh();
        }
        self.baseline = Some(SyncIdentity {
            enabled: self.is_enabled(),
            folder: self.settings.as_ref().map(|s| s.location()),
            key_digest: None,
        });
        self.maintaining_database = true;
        self.pending = false;
        self.stop_watching();
        self.after_queue(move |c| {
            let digest = c.current_key_digest();
            if let Some(b) = c.baseline.as_mut() {
                b.key_digest = digest;
            }
            c.pending = false;
            done(c);
        });
    }

    /// Runs after every outcome (success, failure, interruption), on the main thread:
    /// 1. forget everything read before maintenance;
    /// 2. reload from the database now on disk (a deleted database is not recreated);
    /// 3. resume only if the configuration still matches the one recorded at the start.
    ///
    /// On a mismatch, sync stays paused with a message until the user chooses Sync Now or changes the setup.
    pub fn end_database_maintenance(&mut self) {
        self.maintaining_database = false;
        self.pending = false;
        self.debounce += 1;
        let before = self.baseline.take();
        self.settings = None;
        self.device_id.clear();
        self.device_name.clear();
        self.peers.clear();
        self.conflicts.clear();
        self.has_key = false;
        if !self.store_path.exists() {
            self.changed();
            return; // Delete All: nothing to reload or resume
        }
        self.refresh();
        let Some(current) = self.settings.clone().filter(|s| s.enabled) else {
            return;
        };
        let now = SyncIdentity {
            enabled: true,
            folder: Some(current.location()),
            key_digest: self.current_key_digest(),
        };
        if Some(now) != before || self.device_id.is_empty() {
            self.error = Some(Self::CONFIGURATION_CHANGED_MESSAGE.into());
            self.changed();
            return;
        }
        self.start_watching();
        self.request_sync();
    }

    // MARK: setup and management

    fn begin_op(&mut self, done: ActionDone) -> (u64, Sender<Msg>, Waker) {
        self.next_id += 1;
        self.ops.insert(self.next_id, done);
        let (tx, wake) = self.sender();
        (self.next_id, tx, wake)
    }

    /// Password work (PBKDF2, network) runs on the sync queue, after any active run.
    fn on_queue(
        &mut self,
        done: ActionDone,
        body: impl FnOnce() -> Result<OpOutput, SyncActionError> + Send + 'static,
    ) {
        let (id, tx, wake) = self.begin_op(done);
        self.queue.run(move || {
            let _ = tx.send(Msg::Op { id, result: body() });
            wake();
        });
    }

    fn op_finished(&mut self, id: u64, result: Result<OpOutput, SyncActionError>) {
        let Some(done) = self.ops.remove(&id) else {
            return;
        };
        let outcome = match result {
            Err(e) => Err(e),
            Ok(OpOutput::Connected {
                settings,
                device_name,
                keyring,
                joined,
            }) => self
                .configure(settings, &device_name, &keyring)
                .map(|()| joined),
            Ok(OpOutput::Unlocked) => {
                self.needs_password = false;
                self.error = None;
                self.refresh();
                self.request_sync();
                Ok(false)
            }
            Ok(OpOutput::PasswordChanged) => {
                self.error = None;
                self.refresh();
                self.request_sync();
                Ok(false)
            }
            Ok(OpOutput::DeviceRemoved) => {
                self.refresh();
                Ok(false)
            }
        };
        done(self, outcome);
        self.changed();
    }

    /// Folder sync: joins the group whose key file is in the folder, with its sync password, or starts a new group
    /// there with this password. `done` gets `Ok(true)` when it joined.
    pub fn connect_folder(
        &mut self,
        folder: &Path,
        password: &str,
        device_name: &str,
        done: impl FnOnce(&mut SyncCoordinator, Result<bool, SyncActionError>) + 'static,
    ) {
        if !folder.is_dir() {
            return done(
                self,
                Err(invalid(format!("{} isn't a folder", folder.display()))),
            );
        }
        let path = standardized(folder);
        let s = SyncSettings::new(path.to_string_lossy(), true);
        let Some(storage) = (self.make_watcher)(Path::new(&s.folder)) else {
            return done(
                self,
                Err(invalid(format!("Keyloom can't use {}", s.folder))),
            );
        };
        self.connect(s, storage, password, device_name, Box::new(done));
    }

    /// Sign-in sync (`CloudSync::sign_in` first): the same, in the account's private app folder.
    pub fn connect_provider(
        &mut self,
        provider: &str,
        account: &str,
        password: &str,
        device_name: &str,
        done: impl FnOnce(&mut SyncCoordinator, Result<bool, SyncActionError>) + 'static,
    ) {
        let mut s = SyncSettings::new("", true);
        s.provider = Some(provider.into());
        s.account = Some(account.into());
        let Some(storage) = (self.make_cloud_watcher)(&s) else {
            let name = CloudSync::display_name(&s).unwrap_or_else(|| provider.into());
            return done(self, Err(invalid(format!("Keyloom can't reach {name}"))));
        };
        self.connect(s, storage, password, device_name, Box::new(done));
    }

    fn connect(
        &mut self,
        s: SyncSettings,
        storage: Box<dyn SyncLocation>,
        password: &str,
        device_name: &str,
        done: ActionDone,
    ) {
        if self.maintaining_database {
            return done(
                self,
                Err(invalid(
                    "Finish the current data operation before setting up sync.",
                )),
            );
        }
        if self.is_enabled() {
            return done(self, Err(invalid("sync is already on; disable it first")));
        }
        let (keys, iterations, password) = (
            self.keys.clone(),
            self.password_iterations,
            password.to_string(),
        );
        let device_name = device_name.to_string();
        self.on_queue(done, move || {
            let existing = keys.load()?;
            let (keyring, joined) =
                SyncPassword::connect(&*storage, existing.as_ref(), &password, iterations)?;
            Ok(OpOutput::Connected {
                settings: s,
                device_name,
                keyring: Box::new(keyring),
                joined,
            })
        });
    }

    /// After the password was changed on another device: entered once, then sync resumes.
    pub fn unlock(
        &mut self,
        password: &str,
        done: impl FnOnce(&mut SyncCoordinator, Result<bool, SyncActionError>) + 'static,
    ) {
        let storage = match self.key_file_storage() {
            Ok(s) => s,
            Err(e) => return done(self, Err(e)),
        };
        let (keys, password) = (self.keys.clone(), password.to_string());
        self.on_queue(Box::new(done), move || {
            let existing = keys.load()?;
            keys.save(&SyncPassword::unlock(
                &*storage,
                existing.as_ref(),
                &password,
            )?)?;
            Ok(OpOutput::Unlocked)
        });
    }

    /// A new sync password, or the first one for a group from before passwords. It also replaces the group's key, so
    /// removed devices can't read new changes; the other devices ask for the new password once.
    pub fn change_password(
        &mut self,
        password: &str,
        done: impl FnOnce(&mut SyncCoordinator, Result<bool, SyncActionError>) + 'static,
    ) {
        let storage = match self.key_file_storage() {
            Ok(s) => s,
            Err(e) => return done(self, Err(e)),
        };
        let (keys, iterations, password) = (
            self.keys.clone(),
            self.password_iterations,
            password.to_string(),
        );
        self.on_queue(Box::new(done), move || {
            let keyring = keys.load()?.ok_or(SyncError::NoKeys)?;
            keys.save(&SyncPassword::change(
                &*storage, &keyring, &password, iterations,
            )?)?;
            Ok(OpOutput::PasswordChanged)
        });
    }

    fn key_file_storage(&self) -> Result<Box<dyn SyncLocation>, SyncActionError> {
        if self.maintaining_database {
            return Err(invalid(
                "Finish the current data operation before changing sync.",
            ));
        }
        let Some(settings) = self.settings.as_ref().filter(|s| s.enabled) else {
            return Err(invalid("sync isn't set up"));
        };
        let location = if settings.provider.is_none() {
            (self.make_watcher)(Path::new(&settings.folder))
        } else {
            (self.make_cloud_watcher)(settings)
        };
        location.ok_or_else(|| invalid("Keyloom can't reach the sync location"))
    }

    fn configure(
        &mut self,
        s: SyncSettings,
        device_name: &str,
        keyring: &SyncKeyring,
    ) -> Result<(), SyncActionError> {
        if self.maintaining_database {
            return Err(invalid(
                "Finish the current data operation before setting up sync.",
            ));
        }
        if self.is_enabled() {
            return Err(invalid("sync is already on; disable it first"));
        }
        self.keys.save(keyring)?;
        let mut store = SnippetStore::open(&self.store_path).map_err(store_error)?;
        let name = device_name.trim();
        let saved = store
            .set_sync_device_name(if name.is_empty() {
                Self::DEFAULT_DEVICE_NAME
            } else {
                name
            })
            .map_err(store_error);
        store.close();
        saved?;
        s.save(&self.store_path)?;
        self.settings = Some(s);
        self.error = None;
        self.refresh();
        self.start_watching();
        self.request_sync();
        Ok(())
    }

    /// Turns sync off; local data stays. `forget_key` also removes the key from this computer.
    pub fn disable(&mut self, forget_key: bool) -> Result<(), SyncActionError> {
        self.stop_watching();
        self.pending = false;
        if let Some(mut s) = self.settings.clone() {
            s.enabled = false;
            s.save(&self.store_path)?;
            if self.maintaining_database {
                self.settings = Some(s.clone());
            }
            // Sign out on this computer: a refresh token shouldn't outlive the sync that needed it.
            if let Some(kind) = s.provider.as_deref().and_then(CloudProviderKind::parse) {
                (self.sign_out)(kind);
            }
        }
        self.needs_password = false;
        if forget_key {
            self.keys.delete()?;
            if self.maintaining_database {
                self.has_key = false;
            }
        }
        self.refresh(); // During Delete All, keep the state above without reopening the database.
        self.changed();
        Ok(())
    }

    /// Stops reading the device's changes. Settings then asks for a new password, which locks it out of new ones.
    pub fn remove_device(
        &mut self,
        device_id: &str,
        done: impl FnOnce(&mut SyncCoordinator, Result<bool, SyncActionError>) + 'static,
    ) {
        if device_id == self.device_id {
            return done(
                self,
                Err(invalid("can't remove this computer; disable sync instead")),
            );
        }
        if self.maintaining_database {
            return done(
                self,
                Err(invalid(
                    "Finish the current data operation before changing sync.",
                )),
            );
        }
        let Some(settings) = self.settings.clone() else {
            return done(self, Err(invalid("sync isn't set up")));
        };
        let (store_path, keys, make_runner, id) = (
            self.store_path.clone(),
            self.keys.clone(),
            self.make_runner.clone(),
            device_id.to_string(),
        );
        self.on_queue(Box::new(done), move || {
            make_runner(&settings, &store_path, keys)?.remove_device(&id)?;
            Ok(OpOutput::DeviceRemoved)
        });
    }

    pub fn resolve(&mut self, id: uuid::Uuid, resolution: SyncConflictResolution) {
        if self.maintaining_database {
            self.error =
                Some("Finish the current data operation before resolving conflicts.".into());
            self.changed();
            return;
        }
        let result = SnippetStore::open(&self.store_path).and_then(|mut store| {
            let r = store.resolve_conflict(&id, resolution);
            store.close();
            r
        });
        match result {
            Ok(()) => {
                self.error = None;
                if self.notifies {
                    thread::spawn(ChangeNotification::post);
                }
                self.local_change_notified(); // the resolution is a local write: it syncs on the next run
            }
            Err(e) => {
                let kind = self.conflicts.iter().find(|c| c.id == id).map(|c| c.kind);
                self.error = Some(Self::resolution_message(&e, resolution, kind));
            }
        }
        self.refresh();
    }

    /// Keep Theirs can clash with a shortcut or folder name that exists on this computer; say what to do about it.
    pub fn resolution_message(
        error: &StoreError,
        resolution: SyncConflictResolution,
        kind: Option<SyncRecordKind>,
    ) -> String {
        match error {
            StoreError::Conflict(clash) if resolution == SyncConflictResolution::KeepRemote => {
                let what = if kind == Some(SyncRecordKind::Folder) { "folder" } else { "snippet" };
                let tail = if kind == Some(SyncRecordKind::Snippet) {
                    ", or choose Keep Both to compare them side by side."
                } else {
                    "."
                };
                format!(
                    "Can't keep the other computer's version: {clash}. Rename or delete the clashing {what} on this computer, then choose Keep Theirs again{tail}"
                )
            }
            StoreError::NotFound(_) => "This conflict was already resolved (perhaps in another window or with the keyloom command).".into(),
            other => UserMessage::text(other),
        }
    }
}

fn store_error(e: StoreError) -> SyncActionError {
    SyncActionError::Validation(ValidationError(UserMessage::text(&e)))
}

/// Swift's `standardizedFileURL` for a folder: absolute, with `.` and `..` removed (symlinks are kept).
fn standardized(path: &Path) -> PathBuf {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut out = PathBuf::new();
    for c in absolute.components() {
        match c {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}
