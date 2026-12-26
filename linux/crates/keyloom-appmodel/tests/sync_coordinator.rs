//! Port of the SyncCoordinator parts of `SyncTests.swift` and `UsabilityTests.swift`: run coalescing, the echo window,
//! database maintenance, setup/join/unlock with a real engine and folder, sign-in sync with a fake account, conflicts.
//! Temp databases and in-memory keys only; no Secret Service, no network.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{DateTime, Utc};
use keyloom_appmodel::cloud_sync::SyncLocation;
use keyloom_appmodel::sync_coordinator::{
    ConflictItem, SyncActionError, SyncCoordinator, SyncRunner, SyncSummary,
};
use keyloom_appmodel::user_message::UserMessage;
use keyloom_cloud::CloudProviderKind;
use keyloom_core::Snippet;
use keyloom_storage::{
    SnippetStore, StoreError, SyncConflict, SyncConflictResolution, SyncRecord, SyncRecordKind,
    payload,
};
use keyloom_sync::{
    ChangeHandler, FolderTransport, InMemoryKeyStore, SyncError, SyncKeyFileStorage, SyncKeyStore,
    SyncKeyring, SyncPassword, SyncSettings, SyncTransport,
};
use tempfile::TempDir;

const WAIT: Duration = Duration::from_secs(120);
const PASSWORD: &str = "correct horse battery";

fn temp_store() -> (TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("keyloom.db");
    SnippetStore::open(&path).unwrap().close();
    (dir, path)
}

/// Counts runs; the first run blocks until released, so requests arrive while it is active.
struct FakeRunner {
    runs: Mutex<usize>,
    more_runs: Mutex<usize>,
    gate: Mutex<Option<Receiver<()>>>,
    applied: usize,
}

impl FakeRunner {
    fn new(block_first: bool, more_runs: usize, applied: usize) -> (Arc<Self>, Sender<()>) {
        let (tx, rx) = mpsc::channel();
        let r = FakeRunner {
            runs: Mutex::new(0),
            more_runs: Mutex::new(more_runs),
            gate: Mutex::new(block_first.then_some(rx)),
            applied,
        };
        (Arc::new(r), tx)
    }
    fn runs(&self) -> usize {
        *self.runs.lock().unwrap()
    }
}

struct Shared(Arc<FakeRunner>);

impl SyncRunner for Shared {
    fn run_once(&self) -> Result<SyncSummary, SyncError> {
        *self.0.runs.lock().unwrap() += 1;
        let more = {
            let mut m = self.0.more_runs.lock().unwrap();
            let more = *m > 0;
            *m = m.saturating_sub(1);
            more
        };
        let gate = self.0.gate.lock().unwrap().take();
        if let Some(g) = gate {
            let _ = g.recv();
        }
        Ok(SyncSummary {
            applied: self.0.applied,
            has_more: more,
            ..SyncSummary::default()
        })
    }
    fn rotate_key(&self) -> Result<String, SyncError> {
        Ok("code".into())
    }
    fn remove_device(&self, _: &str) -> Result<String, SyncError> {
        Ok("code".into())
    }
}

fn coordinator(runner: &Arc<FakeRunner>, store: &Path) -> SyncCoordinator {
    SyncSettings::new(std::env::temp_dir().to_string_lossy(), true)
        .save(store)
        .unwrap();
    let r = runner.clone();
    let mut c = SyncCoordinator::new(store, Arc::new(InMemoryKeyStore::new(None)))
        .with_runner(Arc::new(move |_, _, _| {
            Ok(Box::new(Shared(r.clone())) as Box<dyn SyncRunner>)
        }))
        .with_watcher(Arc::new(|_| None))
        .with_notifies(false);
    c.refresh();
    c
}

type Outcome = Rc<RefCell<Option<Result<bool, SyncActionError>>>>;

/// A `done` callback that stores the outcome.
fn capture() -> (
    Outcome,
    impl FnOnce(&mut SyncCoordinator, Result<bool, SyncActionError>) + 'static,
) {
    let slot: Outcome = Rc::new(RefCell::new(None));
    let s = slot.clone();
    (slot, move |_: &mut SyncCoordinator, r| {
        *s.borrow_mut() = Some(r)
    })
}

fn finish(c: &mut SyncCoordinator, slot: &Outcome) -> Result<bool, SyncActionError> {
    assert!(c.wait_until_idle(WAIT));
    slot.borrow_mut().take().expect("action finished")
}

#[test]
fn sync_requests_coalesce_into_one_active_and_one_pending() {
    let (_dir, store) = temp_store();
    let (runner, gate) = FakeRunner::new(true, 0, 0);
    let mut c = coordinator(&runner, &store);
    c.request_sync();
    assert!(c.is_running());
    c.request_sync();
    c.request_sync();
    c.request_sync(); // a burst while running: one pending run
    gate.send(()).unwrap();
    assert!(c.wait_until_idle(WAIT));
    assert_eq!(
        (runner.runs(), c.run_count(), c.is_running()),
        (2, 2, false)
    );
    let s = c.settings().unwrap();
    assert!(s.last_success.is_some() && s.last_error.is_none());
}

#[test]
fn local_write_right_after_an_applying_run_still_schedules_a_sync() {
    let (_dir, store) = temp_store();
    let (runner, _gate) = FakeRunner::new(false, 0, 1);
    let fixed: DateTime<Utc> = DateTime::from_timestamp(1_000_000, 0).unwrap();
    let mut c = coordinator(&runner, &store).with_clock(move || fixed);
    c.request_sync();
    assert!(c.wait_until_idle(WAIT));
    assert!(!c.local_change_notified()); // our own write after applying: ignored
    let mut s = SnippetStore::open(&store).unwrap();
    s.insert(&Snippet::new("T", ";t", "x")).unwrap(); // a save inside the 1 s quiet window
    s.close();
    assert!(c.local_change_notified());
}

#[test]
fn database_maintenance_drains_sync_and_suppresses_new_writers() {
    let (_dir, store) = temp_store();
    let (runner, gate) = FakeRunner::new(true, 0, 0);
    let mut c = coordinator(&runner, &store);
    c.request_sync();
    c.request_sync();
    let began = Rc::new(RefCell::new(false));
    let b = began.clone();
    c.begin_database_maintenance(move |_| *b.borrow_mut() = true);
    c.request_sync(); // refused while maintaining
    gate.send(()).unwrap();
    assert!(c.wait_until_idle(WAIT));
    assert!(*began.borrow());
    assert_eq!((c.run_count(), c.is_running()), (1, false));
    let (slot, done) = capture();
    c.change_password("a long password", done);
    assert!(matches!(
        slot.borrow_mut().take(),
        Some(Err(SyncActionError::Validation(_)))
    ));
    c.request_sync();
    assert!(!c.is_running());
    c.end_database_maintenance(); // resumes by itself: same configuration as before
    assert!(c.wait_until_idle(WAIT));
    assert_eq!(c.run_count(), 2);
    c.begin_database_maintenance(|_| {});
    assert!(c.wait_until_idle(WAIT));
    c.disable(false).unwrap();
    assert!(!c.is_enabled());
    c.end_database_maintenance();
}

#[test]
fn has_more_loops_are_bounded_and_disabled_sync_does_nothing() {
    let (_dir, store) = temp_store();
    let (runner, _gate) = FakeRunner::new(false, 1_000, 0);
    let mut c = coordinator(&runner, &store);
    c.request_sync();
    assert!(c.wait_until_idle(WAIT));
    assert_eq!(runner.runs(), SyncCoordinator::MAX_RUNS_PER_TRIGGER);
    c.disable(false).unwrap();
    c.request_sync();
    assert!(!c.is_running());
    assert_eq!(runner.runs(), SyncCoordinator::MAX_RUNS_PER_TRIGGER);
    assert!(!c.settings().unwrap().enabled);
}

fn real(store: &Path) -> SyncCoordinator {
    let mut c =
        SyncCoordinator::new(store, Arc::new(InMemoryKeyStore::new(None))).with_notifies(false);
    c.password_iterations = 100_000;
    c
}

#[test]
fn set_up_and_join_with_a_password_and_a_real_engine() {
    let folder = tempfile::tempdir().unwrap();
    let changed = "a brand new password";
    let (_da, store_a) = temp_store();
    let mut a = real(&store_a);
    let mut s = SnippetStore::open(&store_a).unwrap();
    s.insert(&Snippet::new("Sig", ";sig", "Best")).unwrap();
    s.close();

    let (slot, done) = capture();
    a.connect_folder(folder.path(), "short", "A", done);
    assert_eq!(
        finish(&mut a, &slot),
        Err(SyncActionError::Sync(SyncError::PasswordTooShort(
            SyncCoordinator::MINIMUM_PASSWORD_LENGTH
        )))
    );
    let (slot, done) = capture();
    a.connect_folder(folder.path(), PASSWORD, "A", done);
    assert_eq!(finish(&mut a, &slot), Ok(false));
    assert!(a.is_enabled() && a.has_password() && a.device_name() == "A");
    assert_eq!(a.settings().unwrap().last_error, None);
    let (slot, done) = capture();
    a.connect_folder(folder.path(), PASSWORD, "again", done); // already on
    assert!(finish(&mut a, &slot).is_err());

    let (_db, store_b) = temp_store();
    let mut b = real(&store_b);
    let (slot, done) = capture();
    b.connect_folder(folder.path(), "not the password", "B", done);
    assert_eq!(
        finish(&mut b, &slot),
        Err(SyncActionError::Sync(SyncError::WrongPassword))
    );
    let (slot, done) = capture();
    b.connect_folder(folder.path(), PASSWORD, "B", done);
    assert_eq!(finish(&mut b, &slot), Ok(true));
    let found = SnippetStore::open(&store_b).unwrap().find(";sig").unwrap();
    assert_eq!(found.map(|s| s.content).as_deref(), Some("Best"));

    // Changed on A: B is asked once, then syncs again.
    let (slot, done) = capture();
    a.change_password(changed, done);
    assert_eq!(finish(&mut a, &slot), Ok(false));
    b.request_sync();
    assert!(b.wait_until_idle(WAIT));
    assert!(b.needs_password());
    let (slot, done) = capture();
    b.unlock(PASSWORD, done);
    assert_eq!(
        finish(&mut b, &slot),
        Err(SyncActionError::Sync(SyncError::WrongPassword))
    );
    let (slot, done) = capture();
    b.unlock(changed, done);
    assert_eq!(finish(&mut b, &slot), Ok(false));
    assert!(!b.needs_password());
    assert_eq!(b.settings().unwrap().last_error, None);
    a.disable(true).unwrap();
    b.disable(true).unwrap();
    assert!(!a.has_key() && !b.is_enabled());
}

#[test]
fn conflict_items_decode_both_sides_and_mask_sensitive_values() {
    let snippet = Snippet::new("Sig", ";sig", "Mine");
    let mut theirs = snippet.clone();
    theirs.content = "Theirs".into();
    let id = snippet.id.hyphenated().to_string().to_uppercase();
    let now = Utc::now();
    let record = |rev, device: &str, deleted, payload| {
        SyncRecord::new(
            SyncRecordKind::Snippet,
            id.clone(),
            rev,
            now,
            device,
            deleted,
            payload,
        )
    };
    let local = record(
        2,
        "me",
        false,
        Some(payload::encode_snippet(&snippet, None)),
    );
    let remote = record(
        3,
        "peer",
        false,
        Some(payload::encode_snippet(&theirs, None)),
    );
    let conflict = |kind, local: Option<SyncRecord>, remote: SyncRecord| SyncConflict {
        id: uuid::Uuid::new_v4(),
        kind,
        record_id: remote.id.clone(),
        local,
        remote,
        detected_at: now,
    };
    let names = HashMap::from([("peer".to_string(), "Work laptop".to_string())]);
    let item = ConflictItem::new(
        &conflict(SyncRecordKind::Snippet, Some(local.clone()), remote),
        &names,
    );
    let l = item.local.as_ref().unwrap();
    assert!(l.title == ";sig" && l.lines.contains(&"Mine".to_string()));
    assert!(
        item.remote.lines.contains(&"Theirs".to_string()) && item.remote.device == "Work laptop"
    );
    assert!(item.can_keep_both());

    let variable = SyncRecord::new(
        SyncRecordKind::Variable,
        "token",
        1,
        now,
        "peer",
        false,
        Some(payload::encode_variable("token", "s3cret", Some(true))),
    );
    let v = ConflictItem::new(
        &conflict(SyncRecordKind::Variable, None, variable),
        &HashMap::new(),
    );
    assert!(v.remote.title == "token" && !v.remote.lines.concat().contains("s3cret"));
    assert!(!v.can_keep_both() && v.local.is_none());

    let tomb = record(4, "peer", true, None);
    let t = ConflictItem::new(
        &conflict(SyncRecordKind::Snippet, Some(local), tomb),
        &HashMap::new(),
    );
    assert!(t.remote.deleted && !t.can_keep_both() && t.remote.lines == ["Deleted"]);
}

/// A sync location in memory: transport + key file, watching succeeds. Nothing reaches the disk or network.
#[derive(Clone, Default)]
struct FakeAccount {
    key: Arc<Mutex<Option<Vec<u8>>>>,
    writes: Arc<Mutex<usize>>,
}

impl SyncKeyFileStorage for FakeAccount {
    fn read_key_file(&self) -> Result<Option<Vec<u8>>, SyncError> {
        Ok(self.key.lock().unwrap().clone())
    }
    fn write_key_file(&self, data: &[u8]) -> Result<(), SyncError> {
        *self.key.lock().unwrap() = Some(data.to_vec());
        *self.writes.lock().unwrap() += 1;
        Ok(())
    }
}

impl SyncTransport for FakeAccount {
    fn device_ids(&self) -> Result<Vec<String>, SyncError> {
        Ok(Vec::new())
    }
    fn read_manifest(&self, _: &str) -> Result<Option<Vec<u8>>, SyncError> {
        Ok(None)
    }
    fn write_manifest(&self, _: &[u8], _: &str) -> Result<(), SyncError> {
        Ok(())
    }
    fn bundle_sequences(&self, _: &str) -> Result<Vec<i64>, SyncError> {
        Ok(Vec::new())
    }
    fn read_bundle(&self, _: &str, _: i64) -> Result<Option<Vec<u8>>, SyncError> {
        Ok(None)
    }
    fn write_bundle(&self, _: &[u8], _: &str, _: i64) -> Result<(), SyncError> {
        Ok(())
    }
    fn start_watching(&self, _: ChangeHandler) -> Result<(), SyncError> {
        Ok(())
    }
    fn stop_watching(&self) {}
    fn key_file_storage(&self) -> Option<&dyn SyncKeyFileStorage> {
        Some(self)
    }
}

/// The CLI disables sync or moves it to another folder while the app runs; the next trigger must use the file.
#[test]
fn request_sync_rereads_settings_and_rewatches_the_folder() {
    let (dir, store) = temp_store();
    let a = dir.path().join("A").to_string_lossy().into_owned();
    let b = dir.path().join("B").to_string_lossy().into_owned();
    SyncSettings::new(a.clone(), true).save(&store).unwrap();
    let used = Arc::new(Mutex::new(Vec::<String>::new()));
    let u = used.clone();
    let mut c = SyncCoordinator::new(&store, Arc::new(InMemoryKeyStore::new(None)))
        .with_runner(Arc::new(move |s, _, _| {
            u.lock().unwrap().push(s.folder.clone());
            Ok(Box::new(Shared(FakeRunner::new(false, 0, 0).0)) as Box<dyn SyncRunner>)
        }))
        .with_watcher(Arc::new(|_| {
            Some(Box::new(FakeAccount::default()) as Box<dyn SyncLocation>)
        }))
        .with_notifies(false);
    c.activate();
    assert!(c.wait_until_idle(WAIT));
    assert_eq!(c.watched_folder(), Some(a.as_str()));
    assert_eq!(*used.lock().unwrap(), std::slice::from_ref(&a));

    SyncSettings::new(b.clone(), true).save(&store).unwrap(); // `keyloom sync setup` elsewhere
    used.lock().unwrap().clear();
    c.request_sync();
    assert!(c.wait_until_idle(WAIT));
    assert_eq!(c.watched_folder(), Some(b.as_str()));
    assert!(!used.lock().unwrap().contains(&a));

    SyncSettings::new(b, false).save(&store).unwrap(); // `keyloom sync disable`
    used.lock().unwrap().clear();
    c.request_sync();
    assert!(!c.is_running() && c.watched_folder().is_none() && !c.settings().unwrap().enabled);
    assert!(used.lock().unwrap().is_empty());
}

/// A run in flight when maintenance starts saves a merged keyring (a peer rotated the key), as SyncEngine.pull does.
struct KeyMergingRunner {
    gate: Mutex<Option<Receiver<()>>>,
    keys: Arc<InMemoryKeyStore>,
    runs: Arc<Mutex<usize>>,
}

impl SyncRunner for KeyMergingRunner {
    fn run_once(&self) -> Result<SyncSummary, SyncError> {
        *self.runs.lock().unwrap() += 1;
        let gate = self.gate.lock().unwrap().take();
        if let Some(g) = gate {
            let _ = g.recv();
            self.keys.save(&SyncKeyring::generate())?;
        }
        Ok(SyncSummary::default())
    }
    fn rotate_key(&self) -> Result<String, SyncError> {
        Ok("code".into())
    }
    fn remove_device(&self, _: &str) -> Result<String, SyncError> {
        Ok("code".into())
    }
}

#[test]
fn key_changed_by_a_drained_run_does_not_pause_sync_after_maintenance() {
    let (_dir, store) = temp_store();
    SyncSettings::new(std::env::temp_dir().to_string_lossy(), true)
        .save(&store)
        .unwrap();
    let keys = Arc::new(InMemoryKeyStore::new(Some(SyncKeyring::generate())));
    let (tx, rx) = mpsc::channel();
    let gate = Arc::new(Mutex::new(Some(rx)));
    let runs = Arc::new(Mutex::new(0));
    let (k, g, r) = (keys.clone(), gate.clone(), runs.clone());
    let mut c = SyncCoordinator::new(&store, keys.clone())
        .with_runner(Arc::new(move |_, _, _| {
            Ok(Box::new(KeyMergingRunner {
                gate: Mutex::new(g.lock().unwrap().take()),
                keys: k.clone(),
                runs: r.clone(),
            }) as Box<dyn SyncRunner>)
        }))
        .with_watcher(Arc::new(|_| None))
        .with_notifies(false);
    c.refresh();
    c.request_sync();
    assert!(c.is_running());
    c.begin_database_maintenance(|_| {});
    tx.send(()).unwrap(); // the run finishes while maintenance waits for it
    assert!(c.wait_until_idle(WAIT));
    c.end_database_maintenance();
    assert!(c.wait_until_idle(WAIT));
    assert_eq!(c.error, None); // resumed by itself: the key changed before maintenance excluded work
    assert_eq!(*runs.lock().unwrap(), 2);
}

/// Sign-in sync: setup stores the provider and account (no folder), keeps the locked key in the account, watches
/// through the provider, and turning sync off signs out.
#[test]
fn connect_to_an_empty_account_starts_a_group_and_stores_its_locked_key() {
    let (_dir, store) = temp_store();
    let account = FakeAccount::default();
    let keys = Arc::new(InMemoryKeyStore::new(None));
    let watched = Arc::new(Mutex::new(Vec::<String>::new()));
    let signed_out = Rc::new(RefCell::new(Vec::new()));
    let (acc, w, so) = (account.clone(), watched.clone(), signed_out.clone());
    let mut c = SyncCoordinator::new(&store, keys.clone())
        .with_runner(Arc::new(|_, _, _| {
            Ok(Box::new(Shared(FakeRunner::new(false, 0, 0).0)) as Box<dyn SyncRunner>)
        }))
        .with_watcher(Arc::new(|_| {
            panic!("folder watcher used for a provider sync")
        }))
        .with_cloud_watcher(Arc::new(move |s| {
            w.lock().unwrap().push(s.location());
            Some(Box::new(acc.clone()) as Box<dyn SyncLocation>)
        }))
        .with_sign_out(move |k| so.borrow_mut().push(k))
        .with_notifies(false);
    c.password_iterations = 100_000;
    let (slot, done) = capture();
    c.connect_provider("googleDrive", "a@example.com", PASSWORD, "A", done);
    assert_eq!(finish(&mut c, &slot), Ok(false));
    assert!(c.is_enabled() && c.has_password());
    let saved = keys.load().unwrap().unwrap();
    let from_account = SyncPassword::unlock(&account, None, PASSWORD).unwrap();
    assert_eq!(from_account.recovery_code(), saved.recovery_code());
    let s = c.settings().unwrap();
    assert_eq!(
        (
            s.provider.as_deref(),
            s.account.as_deref(),
            s.folder.as_str()
        ),
        (Some("googleDrive"), Some("a@example.com"), "")
    );
    let w = watched.lock().unwrap().clone();
    assert!(!w.is_empty() && w.iter().all(|l| l == "googleDrive:a@example.com"));
    assert_eq!(
        c.location_name().as_deref(),
        Some("Google Drive (a@example.com)")
    );
    c.disable(false).unwrap();
    assert_eq!(*signed_out.borrow(), [CloudProviderKind::GoogleDrive]);
    assert!(!c.is_enabled());
}

#[test]
fn connect_to_an_account_with_a_group_joins_with_its_password() {
    let (_dir, store) = temp_store();
    let account = FakeAccount::default();
    let (group, _) = SyncPassword::connect(&account, None, PASSWORD, 100_000).unwrap();
    let keys = Arc::new(InMemoryKeyStore::new(Some(SyncKeyring::generate()))); // left from an unrelated group
    let acc = account.clone();
    let mut c = SyncCoordinator::new(&store, keys.clone())
        .with_runner(Arc::new(|_, _, _| {
            Ok(Box::new(Shared(FakeRunner::new(false, 0, 0).0)) as Box<dyn SyncRunner>)
        }))
        .with_cloud_watcher(Arc::new(move |_| {
            Some(Box::new(acc.clone()) as Box<dyn SyncLocation>)
        }))
        .with_sign_out(|_| {})
        .with_notifies(false);
    let (slot, done) = capture();
    c.connect_provider("oneDrive", "a@example.com", "not the password", "B", done);
    assert_eq!(
        finish(&mut c, &slot),
        Err(SyncActionError::Sync(SyncError::WrongPassword))
    );
    let (slot, done) = capture();
    c.connect_provider("oneDrive", "a@example.com", PASSWORD, "B", done);
    assert_eq!(finish(&mut c, &slot), Ok(true));
    let saved = keys.load().unwrap().unwrap();
    assert_eq!(saved.recovery_code(), group.recovery_code());
    assert!(saved.has_password() && *account.writes.lock().unwrap() == 1 && c.is_enabled());
}

#[test]
fn removing_this_device_is_refused_and_another_runs_on_the_queue() {
    let (_dir, store) = temp_store();
    let (runner, _gate) = FakeRunner::new(false, 0, 0);
    let mut c = coordinator(&runner, &store);
    let own = c.device_id().to_string();
    assert!(!own.is_empty());
    let (slot, done) = capture();
    c.remove_device(&own, done);
    assert!(matches!(
        slot.borrow_mut().take(),
        Some(Err(SyncActionError::Validation(_)))
    ));
    let (slot, done) = capture();
    c.remove_device("ABCDEF", done);
    assert_eq!(finish(&mut c, &slot), Ok(false));
}

// MARK: usability (UsabilityTests.syncSetupAndResolveErrorsAreActionable)

#[test]
fn sync_setup_and_resolve_errors_are_actionable() {
    let (dir, store) = temp_store();
    let mut c = SyncCoordinator::new(&store, Arc::new(InMemoryKeyStore::new(None)))
        .with_watcher(Arc::new(|_| None))
        .with_notifies(false);
    let (slot, done) = capture();
    c.connect_folder(&dir.path().join("missing"), PASSWORD, "A", done);
    let error = slot.borrow_mut().take().unwrap().unwrap_err();
    assert!(
        UserMessage::text(&error).ends_with("isn't a folder."),
        "{error}"
    );
    assert!(!c.is_enabled());

    c.resolve(uuid::Uuid::new_v4(), SyncConflictResolution::KeepRemote); // already resolved elsewhere
    assert!(c.error.as_deref().unwrap().contains("already resolved"));

    let clash = StoreError::Conflict(
        ";a conflicts with ;ab: ;a expands while typing ;ab, so ;ab can never be typed".into(),
    );
    let snippet = SyncCoordinator::resolution_message(
        &clash,
        SyncConflictResolution::KeepRemote,
        Some(SyncRecordKind::Snippet),
    );
    assert!(
        snippet.starts_with("Can't keep the other computer's version: ;a conflicts with ;ab")
            && snippet.contains("Keep Both")
    );
    let folder = SyncCoordinator::resolution_message(
        &StoreError::Conflict("a folder named “Work” already exists".into()),
        SyncConflictResolution::KeepRemote,
        Some(SyncRecordKind::Folder),
    );
    assert!(folder.contains("clashing folder") && !folder.contains("Keep Both"));
    assert_eq!(
        SyncCoordinator::resolution_message(
            &clash,
            SyncConflictResolution::KeepLocal,
            Some(SyncRecordKind::Snippet)
        ),
        UserMessage::text(&clash)
    );
}

#[test]
fn default_keys_stay_in_memory_under_isolation() {
    let dir = tempfile::tempdir().unwrap();
    let paths =
        keyloom_core::Paths::from_env(|k| (k == "KEYLOOM_HOME").then(|| dir.path().to_path_buf()));
    let keys = SyncCoordinator::default_keys(true, &paths);
    keys.save(&SyncKeyring::generate()).unwrap();
    assert!(keys.load().unwrap().is_some());
    assert!(!paths.secrets().exists()); // nothing written to disk, the Secret Service never asked
}

#[test]
fn folder_location_is_used_for_folder_sync_setup() {
    // The default watcher factory makes a FolderTransport; joining reads its key file.
    let folder = tempfile::tempdir().unwrap();
    let (group, _) = SyncPassword::connect(
        &FolderTransport::new(folder.path()),
        None,
        PASSWORD,
        100_000,
    )
    .unwrap();
    let (_dir, store) = temp_store();
    let keys = Arc::new(InMemoryKeyStore::new(None));
    let mut c = SyncCoordinator::new(&store, keys.clone())
        .with_runner(Arc::new(|_, _, _| {
            Ok(Box::new(Shared(FakeRunner::new(false, 0, 0).0)) as Box<dyn SyncRunner>)
        }))
        .with_notifies(false);
    let (slot, done) = capture();
    c.connect_folder(&folder.path().join("."), PASSWORD, "  ", done);
    assert_eq!(finish(&mut c, &slot), Ok(true));
    assert_eq!(
        keys.load().unwrap().unwrap().recovery_code(),
        group.recovery_code()
    );
    assert_eq!(c.device_name(), SyncCoordinator::DEFAULT_DEVICE_NAME);
    assert!(!c.settings().unwrap().folder.ends_with("/."));
}
