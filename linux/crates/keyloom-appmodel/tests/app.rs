//! AppModel: ports of UsabilityTests (quit confirmation), AutoBackupTests (scheduler), DataLifecycleTests (K-08:
//! restore and Delete All run off the main thread, coordinated with the agent), MaintenanceLifecycleTests (Delete All
//! ordering, proof of agent exit) and MaintenanceCrossProcessTests (real child processes holding real `flock`s).
//! Temp folders, fake agents and in-memory sync keys only: systemd, the real agent, the real agent lock, the real data
//! folder and the Secret Service are never touched.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::Utc;
use keyloom_appmodel::agent_monitor::{
    AgentControl, AgentLink, AgentMonitor, LinkError, Registration,
};
use keyloom_appmodel::app::{
    AGENT_NOT_STOPPED_MESSAGE, AppModel, BUSY_MESSAGE, DataOperation, DataOperationControl,
    ISOLATION_MESSAGE, PendingAction,
};
use keyloom_appmodel::auto_backup::BackupFrequency;
use keyloom_appmodel::editor::EditorModel;
use keyloom_appmodel::forms::FormCoordinator;
use keyloom_appmodel::library::SnippetLibrary;
use keyloom_appmodel::settings::{AppSettings, Defaults};
use keyloom_appmodel::sync_coordinator::SyncCoordinator;
use keyloom_appmodel::update_checker::UpdateChecker;
use keyloom_appmodel::user_message::AppError;
use keyloom_appmodel::whats_new::WhatsNew;
use keyloom_core::{Snippet, Trigger, ValidationError};
use keyloom_storage::{DatabaseMaintenanceLock, OpenMode, SnippetStore, StoreError};
use keyloom_sync::{InMemoryKeyStore, SyncKeyStore, SyncKeyring};
use keyloom_update::PackageFormat;
use tempfile::TempDir;

const WAIT: Duration = Duration::from_secs(20);

/// An agent that is never there: no systemctl, no socket.
struct NoAgent;

impl AgentControl for NoAgent {
    fn start(&self) -> keyloom_service::AgentState {
        keyloom_service::AgentState::Stopped
    }
    fn stop(&self) {}
    fn restart(&self) -> keyloom_service::AgentState {
        keyloom_service::AgentState::Stopped
    }
    fn set_start_at_login(&self, _: bool) -> Result<(), String> {
        Ok(())
    }
    fn registration(&self) -> Registration {
        Registration::default()
    }
    fn reconcile(&self) -> Result<keyloom_service::ReconcileResult, String> {
        Ok(keyloom_service::ReconcileResult::NotRegistered)
    }
    fn inputd_state(&self) -> keyloom_service::InputdState {
        keyloom_service::InputdState::Unknown("test".into())
    }
}

impl AgentLink for NoAgent {
    fn status(&self) -> Result<keyloom_ipc::agent::StatusReply, LinkError> {
        Err(LinkError::Unavailable)
    }
    fn set_paused(&self, _: bool) -> Result<bool, LinkError> {
        Err(LinkError::Unavailable)
    }
}

fn sn(name: &str, shortcut: &str, content: &str) -> Snippet {
    Snippet::new(name, shortcut, content)
}

/// A temp parent with a data folder named `keyloom` (LocalData::erase insists) holding `seed`.
struct Fixture {
    parent: TempDir,
}

impl Fixture {
    fn new(seed: &[Snippet]) -> Self {
        let f = Fixture {
            parent: tempfile::tempdir().unwrap(),
        };
        let store = SnippetStore::open(f.db()).unwrap();
        for s in seed {
            store.insert(s).unwrap();
        }
        f
    }
    fn dir(&self) -> PathBuf {
        self.parent.path().join("keyloom")
    }
    fn db(&self) -> PathBuf {
        self.dir().join("keyloom.db")
    }
    fn agent_lock(&self) -> PathBuf {
        self.dir().join("agent.lock")
    }
    fn maintenance_lock(&self) -> PathBuf {
        DatabaseMaintenanceLock::lock_path_for_database(&self.db())
    }
    /// D-3: a backup may not be saved in its source database's folder.
    fn backup_of(&self, db: &Path, name: &str) -> PathBuf {
        let folder = self.parent.path().join("backups");
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join(name);
        SnippetStore::open_mode(db, OpenMode::ReadOnly)
            .unwrap()
            .backup(&path, false, false)
            .unwrap();
        path
    }
    /// A backup of a different library with one snippet ";b".
    fn other_backup(&self) -> PathBuf {
        let other = self.parent.path().join("other.db");
        SnippetStore::open(&other)
            .unwrap()
            .insert(&sn("B", ";b", "b"))
            .unwrap();
        self.backup_of(&other, "backup.db")
    }
    fn kept_files(&self) -> usize {
        std::fs::read_dir(self.dir())
            .map(|d| {
                d.filter_map(|e| e.ok())
                    .filter(|e| e.file_name().to_string_lossy().contains(".before-restore-"))
                    .count()
            })
            .unwrap_or(0)
    }
}

fn shortcuts(db: &Path) -> Vec<String> {
    SnippetStore::open(db)
        .unwrap()
        .all()
        .unwrap()
        .into_iter()
        .map(|s| s.shortcut)
        .collect()
}

fn model_with(
    control: DataOperationControl,
    db: &Path,
    keys: Arc<dyn SyncKeyStore>,
    isolated: bool,
) -> (TempDir, AppModel) {
    model_full(control, db, keys, isolated, true)
}

/// `agent_isolated`: the agent monitor refuses lifecycle changes as under test isolation (its fake control is harmless
/// either way).
fn model_full(
    control: DataOperationControl,
    db: &Path,
    keys: Arc<dyn SyncKeyStore>,
    isolated: bool,
    agent_isolated: bool,
) -> (TempDir, AppModel) {
    let tmp = tempfile::tempdir().unwrap();
    let settings = AppSettings::for_testing(Defaults::in_memory(), tmp.path().join("autostart"));
    let forms = FormCoordinator::new(|| None, db);
    let sync = SyncCoordinator::new(db, keys).with_notifies(false);
    let updates = UpdateChecker::new(
        None,
        "1.0.0",
        PackageFormat::TarGz,
        tmp.path().join("updates.json"),
    );
    let paths = keyloom_core::Paths {
        data: tmp.path().join("data"),
        config: tmp.path().join("config"),
        runtime: tmp.path().join("run"),
    };
    let agent = AgentMonitor::new(paths, Arc::new(NoAgent), Arc::new(NoAgent))
        .with_isolation(Arc::new(move || agent_isolated));
    let model = AppModel::new(
        settings,
        agent,
        forms,
        sync,
        updates,
        control,
        Box::new(move || isolated),
    );
    (tmp, model)
}

fn model(control: DataOperationControl, db: &Path) -> (TempDir, AppModel) {
    model_with(control, db, Arc::new(InMemoryKeyStore::new(None)), false)
}

fn no_control() -> DataOperationControl {
    DataOperationControl {
        hold_agent_lock: Box::new(|| None),
        stop: Box::new(|| {}),
        can_manage_login_items: Box::new(|| false),
        uninstall_login_items: Box::new(|| Ok(())),
        notify_change: Box::new(|| {}),
        wait_for_registration_changes: Box::new(|| true),
    }
}

type Slot<T> = Arc<Mutex<Option<T>>>;

fn slot<T>() -> Slot<T> {
    Arc::new(Mutex::new(None))
}

/// Starts a restore and waits for its result.
fn restore(app: &mut AppModel, backup: &Path, db: &Path) -> Result<PathBuf, AppError> {
    let out: Slot<Result<PathBuf, AppError>> = slot();
    let o = out.clone();
    app.begin_restore(backup, db, move |_, r| *o.lock().unwrap() = Some(r))?;
    assert!(app.wait_until_idle(WAIT));
    out.lock().unwrap().take().expect("restore finished")
}

/// Starts Delete All and waits for its problems.
fn delete_all(app: &mut AppModel, remove_key: bool, remove_login: bool, dir: &Path) -> Vec<String> {
    let out: Slot<Vec<String>> = slot();
    let o = out.clone();
    if let Err(refused) = app.begin_delete_all(remove_key, remove_login, dir, move |_, p| {
        *o.lock().unwrap() = Some(p)
    }) {
        return refused;
    }
    assert!(app.wait_until_idle(WAIT));
    out.lock().unwrap().take().expect("delete finished")
}

fn is_validation(e: &AppError, message: &str) -> bool {
    e.downcast_ref::<ValidationError>()
        .is_some_and(|v| v.0 == message)
}

// MARK: UsabilityTests: unsaved changes, windows, startup

#[test]
fn quitting_asks_about_a_draft_stashed_when_the_window_closed() {
    let f = Fixture::new(&[]);
    let (_t, mut m) = model(no_control(), &f.db());
    assert!(!m.needs_quit_confirmation() && m.quit_prompt().is_none());
    m.has_unsaved_changes = true; // editor open and dirty
    assert!(m.needs_quit_confirmation());
    assert_eq!(
        m.quit_prompt().unwrap().informative,
        "The snippet you're editing hasn't been saved."
    );
    let mut draft = EditorModel::new_snippet(None, Trigger::Immediate);
    draft.draft.content = "unsaved".into();
    m.main_window_closed(Some(draft)); // window closed: flag cleared, but the draft lives on in memory
    assert!(!m.has_unsaved_changes && m.needs_quit_confirmation());
    assert!(
        m.quit_prompt()
            .unwrap()
            .informative
            .contains("when you closed the window")
    );
    let restored = m.main_window_opened().unwrap();
    assert_eq!(restored.draft.content, "unsaved");
    m.main_window_closed(Some(EditorModel::new_snippet(None, Trigger::Immediate))); // clean: nothing to lose
    assert!(m.stashed_draft.is_none() && !m.needs_quit_confirmation());
}

#[test]
fn pending_actions_and_window_policy() {
    let f = Fixture::new(&[]);
    let (_t, mut m) = model(no_control(), &f.db());
    m.pending_action = Some(PendingAction::Search);
    assert_eq!(m.take_pending_action(), Some(PendingAction::Search));
    assert_eq!(m.take_pending_action(), None);
    assert!(!m.quits_when_last_window_closes()); // tray icon shown by default
    m.settings.set_show_menu_bar_icon(false);
    assert!(m.quits_when_last_window_closes());
}

#[test]
fn startup_shows_whats_new_once_and_stays_quiet_at_login() {
    let f = Fixture::new(&[]);
    let (_t, mut m) = model(no_control(), &f.db());
    let first = m.startup("1.0.0", false); // fresh install: nothing, but remembered
    assert!(first.whats_new.is_none() && first.show_main_window);
    let d = m.settings.defaults().clone();
    WhatsNew::remember("1.1.0", "- New", &d);
    let login = m.startup("1.1.0", true);
    assert!(login.whats_new.is_none() && !login.show_main_window); // left for the next time the app is opened
    let opened = m.startup("1.1.0", false);
    assert_eq!(opened.whats_new.unwrap().notes.as_deref(), Some("- New"));
    assert!(m.startup("1.1.0", false).whats_new.is_none());
}

// MARK: AutoBackupTests: the scheduler

#[test]
fn scheduler_runs_only_when_due_and_records_the_time() {
    let f = Fixture::new(&[sn("Sig", ";sig", "Best regards")]);
    let backups = tempfile::tempdir().unwrap();
    let defaults = Defaults::open(f.parent.path().join("config/settings.json"));
    let (_t, mut app) = model(no_control(), &f.db());
    app.settings = AppSettings::for_testing(defaults.clone(), f.parent.path().join("autostart"));
    let now = Utc::now();

    assert!(!app.run_auto_backup_if_due(now, &f.db())); // off: nothing
    assert!(app.settings.last_auto_backup().is_none());

    app.settings
        .set_auto_backup_frequency(BackupFrequency::Daily);
    app.settings
        .set_auto_backup_folder(Some(backups.path().to_string_lossy().into_owned()));
    assert!(app.run_auto_backup_if_due(now, &f.db()));
    assert_eq!(
        app.data_operation(),
        Some(DataOperation::TransferringArchive)
    );
    assert!(app.wait_until_idle(WAIT));
    assert_eq!(app.settings.last_auto_backup(), Some(now));
    assert!(app.auto_backup_error.is_none());
    assert!(!app.run_auto_backup_if_due(now + chrono::Duration::seconds(60), &f.db())); // not due again yet
    assert_eq!(std::fs::read_dir(backups.path()).unwrap().count(), 1);

    app.settings.set_auto_backup_folder(Some(
        backups
            .path()
            .join("missing")
            .to_string_lossy()
            .into_owned(),
    ));
    assert!(app.run_auto_backup_if_due(now + chrono::Duration::days(2), &f.db()));
    assert!(app.wait_until_idle(WAIT));
    assert!(app.auto_backup_error.is_some());
    assert_eq!(app.settings.last_auto_backup(), Some(now)); // a failure doesn't count as a backup
    let reread = AppSettings::for_testing(
        Defaults::open(f.parent.path().join("config/settings.json")),
        f.parent.path(),
    );
    assert_eq!(reread.auto_backup_frequency(), BackupFrequency::Daily); // persisted
}

// MARK: DataLifecycleTests K-08

/// A systemd stand-in: each lock probe blocks like `systemctl` does; the agent exits `exit_after` after `stop()`
/// (never, when None).
struct FakeAgent {
    stopped_at: Mutex<Option<Instant>>,
    stops: Mutex<usize>,
    notifications: Mutex<usize>,
    call_delay: Duration,
    exit_after: Option<Duration>,
    /// A temp stand-in for the agent's single-instance lock (never the real one).
    lock_dir: TempDir,
}

impl FakeAgent {
    fn new(call_delay_ms: u64, exit_after_ms: Option<u64>) -> Arc<Self> {
        Arc::new(FakeAgent {
            stopped_at: Mutex::new(None),
            stops: Mutex::new(0),
            notifications: Mutex::new(0),
            call_delay: Duration::from_millis(call_delay_ms),
            exit_after: exit_after_ms.map(Duration::from_millis),
            lock_dir: tempfile::tempdir().unwrap(),
        })
    }
    fn stops(&self) -> usize {
        *self.stops.lock().unwrap()
    }
    fn notifications(&self) -> usize {
        *self.notifications.lock().unwrap()
    }
    fn control(self: &Arc<Self>) -> DataOperationControl {
        let (a, b, c) = (self.clone(), self.clone(), self.clone());
        DataOperationControl {
            hold_agent_lock: Box::new(move || {
                std::thread::sleep(a.call_delay); // a blocking call: never on the main thread
                let exited = a
                    .stopped_at
                    .lock()
                    .unwrap()
                    .is_some_and(|at| a.exit_after.is_some_and(|after| at.elapsed() >= after));
                exited
                    .then(|| {
                        DatabaseMaintenanceLock::try_hold_agent_lock(
                            &a.lock_dir.path().join("agent.lock"),
                        )
                    })
                    .flatten()
            }),
            stop: Box::new(move || {
                *b.stops.lock().unwrap() += 1;
                b.stopped_at
                    .lock()
                    .unwrap()
                    .get_or_insert_with(Instant::now);
            }),
            can_manage_login_items: Box::new(|| false),
            uninstall_login_items: Box::new(|| Ok(())),
            notify_change: Box::new(move || *c.notifications.lock().unwrap() += 1),
            wait_for_registration_changes: Box::new(|| true),
        }
    }
}

#[test]
fn delete_all_never_blocks_the_main_thread() {
    let f = Fixture::new(&[sn("A", ";a", "a")]);
    let agent = FakeAgent::new(150, Some(600));
    let (_t, mut app) = model(agent.control(), &f.db());
    let out: Slot<Vec<String>> = slot();
    let o = out.clone();
    app.begin_delete_all(true, false, &f.dir(), move |_, p| {
        *o.lock().unwrap() = Some(p)
    })
    .unwrap();
    // The main thread keeps running while the operation waits for the agent.
    let (mut ticks, mut saw_progress) = (0, false);
    let start = Instant::now();
    while out.lock().unwrap().is_none() && start.elapsed() < WAIT {
        if app.data_operation() == Some(DataOperation::DeletingAllData) {
            saw_progress = true;
        }
        app.pump();
        ticks += 1;
        std::thread::sleep(Duration::from_millis(10));
    }
    let problems = out.lock().unwrap().take().unwrap();
    assert!(problems.is_empty(), "{problems:?}");
    assert!(
        saw_progress && ticks >= 20,
        "main thread ticks while deleting: {ticks}"
    );
    assert_eq!((agent.stops(), agent.notifications()), (1, 1));
    assert!(!f.dir().exists());
    assert_eq!(app.data_operation(), None);
    assert!(!app.sync.is_maintaining_database());
}

#[test]
fn delete_all_aborts_without_deleting_when_the_agent_wont_stop() {
    let f = Fixture::new(&[sn("A", ";a", "a")]);
    let agent = FakeAgent::new(10, None);
    let (_t, mut app) = model(agent.control(), &f.db());
    app.agent_stop_timeout = Duration::from_millis(300);
    assert_eq!(
        delete_all(&mut app, true, false, &f.dir()),
        [AGENT_NOT_STOPPED_MESSAGE]
    );
    assert_eq!(shortcuts(&f.db()), [";a"]);
    assert_eq!(agent.notifications(), 0);
    assert_eq!(app.data_operation(), None);
    assert!(!app.sync.is_maintaining_database());
    // Consistent afterwards: a retry once the agent can stop succeeds.
    let (_t2, mut retry) = model(FakeAgent::new(10, Some(0)).control(), &f.db());
    assert!(delete_all(&mut retry, false, false, &f.dir()).is_empty());
    assert!(!f.dir().exists());
}

#[test]
fn restore_and_delete_all_cannot_overlap_and_libraries_wait() {
    let f = Fixture::new(&[sn("A", ";a", "a")]);
    let backup = f.backup_of(&f.db(), "b.db");
    let agent = FakeAgent::new(50, Some(500));
    let (_t, mut app) = model(agent.control(), &f.db());
    let mut lib = SnippetLibrary::new(f.db(), false);
    lib.open();
    let out: Slot<Vec<String>> = slot();
    let o = out.clone();
    app.begin_delete_all(false, false, &f.dir(), move |_, p| {
        *o.lock().unwrap() = Some(p)
    })
    .unwrap();
    assert!(app.begin_restore(&backup, &f.db(), |_, _| {}).is_err());
    assert_eq!(
        app.begin_delete_all(false, false, &f.dir(), |_, _| {}),
        Err(vec![BUSY_MESSAGE.to_owned()])
    );
    assert!(lib.save(&sn("B", ";b", "b"), true).is_err()); // no reopen mid-deletion
    lib.reload();
    assert_eq!(lib.snippets().len(), 1); // keeps showing what it had
    assert!(app.wait_until_idle(WAIT));
    assert!(out.lock().unwrap().take().unwrap().is_empty());
    assert!(!f.dir().exists());
    lib.reload();
    assert!(lib.snippets().is_empty() && lib.load_error().is_none());
    lib.close();
}

#[test]
fn the_agent_monitor_refuses_lifecycle_changes_while_data_is_replaced() {
    let f = Fixture::new(&[sn("A", ";a", "a")]);
    let agent = FakeAgent::new(50, Some(400));
    let (_t, mut app) = model_full(
        agent.control(),
        &f.db(),
        Arc::new(InMemoryKeyStore::new(None)),
        false,
        false,
    );
    let out: Slot<Vec<String>> = slot();
    let o = out.clone();
    app.begin_delete_all(false, false, &f.dir(), move |_, p| {
        *o.lock().unwrap() = Some(p)
    })
    .unwrap();
    app.agent.start();
    assert_eq!(
        app.agent.last_error.as_deref(),
        Some(AgentMonitor::DATABASE_MAINTENANCE_MESSAGE)
    );
    assert!(app.wait_until_idle(WAIT));
    assert!(out.lock().unwrap().take().unwrap().is_empty());
    app.agent.last_error = None;
    app.agent.start(); // allowed again afterwards
    assert_ne!(
        app.agent.last_error.as_deref(),
        Some(AgentMonitor::DATABASE_MAINTENANCE_MESSAGE)
    );
}

#[test]
fn restore_replaces_the_library_and_notifies() {
    let f = Fixture::new(&[sn("A", ";a", "a")]);
    let backup = f.backup_of(&f.db(), "b.db");
    SnippetStore::open(f.db())
        .unwrap()
        .insert(&sn("B", ";b", "b"))
        .unwrap();
    let agent = FakeAgent::new(150, Some(500));
    let (_t, mut app) = model(agent.control(), &f.db());
    let kept = restore(&mut app, &backup, &f.db()).unwrap();
    assert_eq!(shortcuts(&f.db()), [";a"]);
    assert_eq!(shortcuts(&kept), [";a", ";b"]);
    assert_eq!((agent.notifications(), agent.stops()), (1, 1));
    assert_eq!(app.data_operation(), None);
    // A rejected backup changes nothing and leaves the model idle.
    let junk = f.dir().join("junk.db");
    std::fs::write(&junk, "junk").unwrap();
    let err = restore(&mut app, &junk, &f.db()).unwrap_err();
    assert!(err.downcast_ref::<StoreError>().is_some(), "{err}");
    assert_eq!(shortcuts(&f.db()), [";a"]);
    assert_eq!(app.data_operation(), None);
    assert_eq!(agent.notifications(), 1);
    assert!(!app.sync.is_maintaining_database());
}

#[test]
fn restore_aborts_when_agent_shutdown_cannot_be_confirmed() {
    let f = Fixture::new(&[sn("Before", ";before", "backup")]);
    let backup = f.backup_of(&f.db(), "backup.db");
    SnippetStore::open(f.db())
        .unwrap()
        .insert(&sn("After", ";after", "live"))
        .unwrap();
    let agent = FakeAgent::new(10, None);
    let (_t, mut app) = model(agent.control(), &f.db());
    app.agent_stop_timeout = Duration::from_millis(100);
    let err = restore(&mut app, &backup, &f.db()).unwrap_err();
    assert!(is_validation(&err, AGENT_NOT_STOPPED_MESSAGE), "{err}");
    assert_eq!(shortcuts(&f.db()), [";after", ";before"]);
    assert_eq!((agent.stops(), agent.notifications()), (1, 0));
    assert_eq!(app.data_operation(), None);
}

#[test]
fn archive_work_runs_off_main_and_clears_the_progress_state() {
    let f = Fixture::new(&[]);
    let (_t, mut app) = model(no_control(), &f.db());
    let main = std::thread::current().id();
    let out: Slot<Result<bool, AppError>> = slot();
    let o = out.clone();
    app.begin_archive_operation(
        move || Ok(std::thread::current().id() != main),
        move |_, r| *o.lock().unwrap() = Some(r),
    )
    .unwrap();
    assert!(app.begin_archive_operation(|| Ok(()), |_, _| {}).is_err()); // one at a time
    assert!(app.wait_until_idle(WAIT));
    assert!(out.lock().unwrap().take().unwrap().unwrap());
    let failed: Slot<Result<i32, AppError>> = slot();
    let fl = failed.clone();
    app.begin_archive_operation(
        || Err(ValidationError("test failure".into()).into()),
        move |_, r| *fl.lock().unwrap() = Some(r),
    )
    .unwrap();
    assert!(app.wait_until_idle(WAIT));
    let err = failed.lock().unwrap().take().unwrap().unwrap_err();
    assert!(is_validation(&err, "test failure"));
    assert_eq!(app.data_operation(), None);
}

#[test]
fn delete_all_is_blocked_under_test_isolation() {
    let f = Fixture::new(&[sn("A", ";a", "a")]);
    let agent = FakeAgent::new(0, Some(0));
    let (_t, mut app) = model_with(
        agent.control(),
        &f.db(),
        Arc::new(InMemoryKeyStore::new(None)),
        true,
    );
    assert_eq!(
        delete_all(&mut app, true, true, &f.dir()),
        [ISOLATION_MESSAGE]
    );
    assert!(f.db().exists() && agent.stops() == 0);
    // Restore is allowed (it replaces the isolated library) and doesn't touch the agent.
    let backup = f.other_backup();
    restore(&mut app, &backup, &f.db()).unwrap();
    assert_eq!(shortcuts(&f.db()), [";b"]);
    assert_eq!(agent.stops(), 0);
}

// MARK: MaintenanceLifecycleTests

/// An agent that holds a real single-instance lock file (in a temp folder) until it exits `exit_delay` after `stop()`;
/// None = it never exits. Records each call in order.
struct FakeAgentProcess {
    lock_path: PathBuf,
    _dir: TempDir,
    held: Arc<Mutex<Option<DatabaseMaintenanceLock>>>,
    log: Arc<Mutex<Vec<String>>>,
    exit_delay: Option<Duration>,
}

impl FakeAgentProcess {
    fn new(exit_delay_ms: Option<u64>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let lock_path = dir.path().join("agent.lock");
        let held = DatabaseMaintenanceLock::try_hold_agent_lock(&lock_path);
        assert!(held.is_some());
        FakeAgentProcess {
            lock_path,
            _dir: dir,
            held: Arc::new(Mutex::new(held)),
            log: Arc::new(Mutex::new(Vec::new())),
            exit_delay: exit_delay_ms.map(Duration::from_millis),
        }
    }
    fn log(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }
    fn control(&self) -> DataOperationControl {
        let (p1, p2) = (self.lock_path.clone(), self.lock_path.clone());
        let (l1, l2, l3) = (self.log.clone(), self.log.clone(), self.log.clone());
        let held = self.held.clone();
        let delay = self.exit_delay;
        DataOperationControl {
            hold_agent_lock: Box::new(move || {
                l1.lock().unwrap().push("holdAgentLock".into());
                DatabaseMaintenanceLock::try_hold_agent_lock(&p1)
            }),
            stop: Box::new(move || {
                l2.lock().unwrap().push("stop".into());
                if let Some(delay) = delay {
                    let held = held.clone();
                    std::thread::spawn(move || {
                        std::thread::sleep(delay);
                        *held.lock().unwrap() = None;
                    });
                }
            }),
            can_manage_login_items: Box::new(|| true),
            uninstall_login_items: Box::new(move || {
                // A restart attempted now (systemd, a login item) can't take the lock while maintenance holds it.
                let blocked = DatabaseMaintenanceLock::try_hold_agent_lock(&p2).is_none();
                l3.lock().unwrap().push(if blocked {
                    "uninstall(restart blocked)".into()
                } else {
                    "uninstall(restart possible)".into()
                });
                Ok(())
            }),
            notify_change: Box::new(|| {}),
            wait_for_registration_changes: Box::new(|| true),
        }
    }
}

#[test]
fn failed_shutdown_changes_no_login_items_key_or_data() {
    let f = Fixture::new(&[sn("A", ";a", "a")]);
    let agent = FakeAgentProcess::new(None);
    let keys = Arc::new(InMemoryKeyStore::new(Some(SyncKeyring::generate())));
    let (_t, mut app) = model_with(agent.control(), &f.db(), keys.clone(), false);
    app.settings.set_open_at_login(true).unwrap();
    app.agent_stop_timeout = Duration::from_millis(300);
    assert_eq!(
        delete_all(&mut app, true, true, &f.dir()),
        [AGENT_NOT_STOPPED_MESSAGE]
    );
    assert!(!agent.log().iter().any(|c| c.starts_with("uninstall"))); // login items untouched
    assert!(app.settings.open_at_login());
    assert!(keys.load().unwrap().is_some()); // credentials untouched
    assert_eq!(shortcuts(&f.db()), [";a"]);
    assert_eq!(app.data_operation(), None);
}

#[test]
fn delayed_agent_exit_is_awaited_and_login_items_change_only_after_proof() {
    let f = Fixture::new(&[sn("A", ";a", "a")]);
    let agent = FakeAgentProcess::new(Some(1000)); // well past the 100 ms poll
    let keys = Arc::new(InMemoryKeyStore::new(Some(SyncKeyring::generate())));
    let (_t, mut app) = model_with(agent.control(), &f.db(), keys.clone(), false);
    app.settings.set_open_at_login(true).unwrap();
    let problems = delete_all(&mut app, true, true, &f.dir());
    assert!(problems.is_empty(), "{problems:?}");
    let log = agent.log();
    let stop = log.iter().position(|c| c == "stop").unwrap();
    let uninstall = log.iter().position(|c| c.starts_with("uninstall")).unwrap();
    assert!(stop < uninstall);
    assert_eq!(log[uninstall], "uninstall(restart blocked)");
    assert!(
        log[..uninstall]
            .iter()
            .filter(|c| *c == "holdAgentLock")
            .count()
            >= 3
    ); // still alive at the first checks
    assert!(!f.dir().exists());
    assert!(!app.settings.open_at_login()); // the autostart entry went with the login items
    assert!(keys.load().unwrap().is_none()); // the sync key was removed as asked
    // Released afterwards: a new agent may start.
    assert!(DatabaseMaintenanceLock::try_hold_agent_lock(&agent.lock_path).is_some());
}

#[test]
fn keeping_the_sync_key_and_login_items_when_not_asked() {
    let f = Fixture::new(&[sn("A", ";a", "a")]);
    let agent = FakeAgentProcess::new(Some(0));
    let keys = Arc::new(InMemoryKeyStore::new(Some(SyncKeyring::generate())));
    let (_t, mut app) = model_with(agent.control(), &f.db(), keys.clone(), false);
    app.settings.set_open_at_login(true).unwrap();
    assert!(delete_all(&mut app, false, false, &f.dir()).is_empty());
    assert!(keys.load().unwrap().is_some());
    assert!(app.settings.open_at_login());
    assert!(!agent.log().iter().any(|c| c.starts_with("uninstall")));
}

#[test]
fn a_pending_registration_change_refuses_delete_all_and_restore() {
    let f = Fixture::new(&[sn("A", ";a", "a")]);
    let backup = f.other_backup();
    let mut control = no_control();
    control.wait_for_registration_changes = Box::new(|| false);
    let (_t, mut app) = model(control, &f.db());
    assert_eq!(
        delete_all(&mut app, false, false, &f.dir()),
        [keyloom_appmodel::app::REGISTRATION_BUSY_MESSAGE]
    );
    let err = restore(&mut app, &backup, &f.db()).unwrap_err();
    assert!(is_validation(
        &err,
        keyloom_appmodel::app::REGISTRATION_BUSY_MESSAGE
    ));
    assert_eq!(shortcuts(&f.db()), [";a"]);
    assert!(!app.sync.is_maintaining_database());
}

// MARK: MaintenanceCrossProcessTests: real child processes holding real flocks

/// A child process (perl) holding `flock` on `path` until it is signalled. `ignore_term`: an agent that never exits on
/// SIGTERM.
struct LockHolder {
    child: Child,
}

impl LockHolder {
    const SCRIPT: &'static str = "$SIG{TERM}='IGNORE' if $ARGV[2]; use Fcntl ':flock'; open(my $f, '>>', $ARGV[0]) or die; \
        flock($f, ($ARGV[1] eq 'ex' ? LOCK_EX : LOCK_SH) | LOCK_NB) or exit 3; $|=1; print \"held\\n\"; sleep 300;";

    fn new(path: &Path, exclusive: bool, ignore_term: bool) -> Self {
        use std::io::BufRead;
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut child = Command::new("perl")
            .args([
                "-e",
                Self::SCRIPT,
                path.to_str().unwrap(),
                if exclusive { "ex" } else { "sh" },
                if ignore_term { "1" } else { "0" },
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("perl is needed for the cross-process tests");
        let mut line = String::new();
        std::io::BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        assert_eq!(
            line.trim(),
            "held",
            "lock holder exited before holding {}",
            path.display()
        );
        LockHolder { child }
    }

    fn pid(&self) -> u32 {
        self.child.id()
    }

    fn is_running(&mut self) -> bool {
        self.child.try_wait().unwrap().is_none()
    }

    fn wait_exited_from_sigterm(&mut self) -> bool {
        use std::os::unix::process::ExitStatusExt;
        self.child.wait().unwrap().signal() == Some(15)
    }

    /// SIGKILL (also beats an ignored SIGTERM) and reap.
    fn stop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for LockHolder {
    fn drop(&mut self) {
        self.stop();
    }
}

fn sigterm(pid: u32) {
    let _ = Command::new("kill")
        .args(["-TERM", &pid.to_string()])
        .status();
}

/// The real control path except systemd: `stop` sends SIGTERM to the agent child, `hold_agent_lock` takes the real
/// flock on the fixture's agent lock.
fn cross_process_app(
    f: &Fixture,
    agent_pid: Option<u32>,
    log: &Arc<Mutex<Vec<String>>>,
    timeout: Duration,
) -> (TempDir, AppModel) {
    let lock = f.agent_lock();
    let (l1, l2, l3) = (log.clone(), log.clone(), log.clone());
    let control = DataOperationControl {
        hold_agent_lock: Box::new(move || {
            let held = DatabaseMaintenanceLock::try_hold_agent_lock(&lock);
            l1.lock().unwrap().push(
                if held.is_some() {
                    "hold:ok"
                } else {
                    "hold:busy"
                }
                .into(),
            );
            held
        }),
        stop: Box::new(move || {
            l2.lock().unwrap().push("stop".into());
            if let Some(pid) = agent_pid {
                sigterm(pid);
            }
        }),
        can_manage_login_items: Box::new(|| false),
        uninstall_login_items: Box::new(move || {
            l3.lock().unwrap().push("uninstall".into());
            Ok(())
        }),
        notify_change: Box::new(|| {}),
        wait_for_registration_changes: Box::new(|| true),
    };
    let (t, mut app) = model_with(
        control,
        &f.db(),
        Arc::new(InMemoryKeyStore::new(Some(SyncKeyring::generate()))),
        false,
    );
    app.agent_stop_timeout = timeout;
    (t, app)
}

fn values(log: &Arc<Mutex<Vec<String>>>) -> Vec<String> {
    log.lock().unwrap().clone()
}

#[test]
fn cross_process_restore_waits_for_the_real_agent_to_exit() {
    let f = Fixture::new(&[sn("A", ";a", "a")]);
    let backup = f.other_backup();
    let mut agent = LockHolder::new(&f.agent_lock(), true, false);
    let log = Arc::new(Mutex::new(Vec::new()));
    let (_t, mut app) = cross_process_app(&f, Some(agent.pid()), &log, Duration::from_secs(5));
    restore(&mut app, &backup, &f.db()).unwrap();
    assert!(agent.wait_exited_from_sigterm());
    let v = values(&log);
    assert_eq!(v[..2], ["hold:busy", "stop"]);
    assert_eq!(v.last().map(String::as_str), Some("hold:ok")); // proof came only after exit
    assert_eq!(shortcuts(&f.db()), [";b"]); // integrity-checked open
    assert_eq!(f.kept_files(), 1);
}

#[test]
fn cross_process_delete_all_waits_for_the_real_agent_to_exit() {
    let f = Fixture::new(&[sn("A", ";a", "a")]);
    let mut agent = LockHolder::new(&f.agent_lock(), true, false);
    let log = Arc::new(Mutex::new(Vec::new()));
    let (_t, mut app) = cross_process_app(&f, Some(agent.pid()), &log, Duration::from_secs(5));
    let problems = delete_all(&mut app, false, false, &f.dir());
    assert!(problems.is_empty(), "{problems:?}");
    assert!(agent.wait_exited_from_sigterm());
    let v = values(&log);
    assert_eq!(v.first().map(String::as_str), Some("hold:busy"));
    assert!(v.contains(&"stop".to_owned()));
    assert!(!f.dir().exists());
    let leftovers = std::fs::read_dir(f.parent.path())
        .unwrap()
        .filter(|e| {
            e.as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".keyloom-deleting-")
        })
        .count();
    assert_eq!(leftovers, 0);
}

#[test]
fn cross_process_agent_that_ignores_sigterm_blocks_restore_and_delete_all() {
    let f = Fixture::new(&[sn("A", ";a", "a")]);
    let backup = f.other_backup();
    let mut agent = LockHolder::new(&f.agent_lock(), true, true);
    let log = Arc::new(Mutex::new(Vec::new()));
    let (_t, mut app) = cross_process_app(&f, Some(agent.pid()), &log, Duration::from_millis(400));
    let before = std::fs::read(f.db()).unwrap();
    let err = restore(&mut app, &backup, &f.db()).unwrap_err();
    assert!(is_validation(&err, AGENT_NOT_STOPPED_MESSAGE), "{err}");
    assert_eq!(
        delete_all(&mut app, false, false, &f.dir()),
        [AGENT_NOT_STOPPED_MESSAGE]
    );
    let v = values(&log);
    assert!(agent.is_running());
    assert_eq!(v.iter().filter(|c| *c == "stop").count(), 2);
    assert!(!v.contains(&"hold:ok".to_owned()));
    assert_eq!(std::fs::read(f.db()).unwrap(), before);
    assert_eq!(f.kept_files(), 0);
    assert_eq!(shortcuts(&f.db()), [";a"]); // integrity-checked open
}

#[test]
fn cross_process_shared_writer_blocks_maintenance_until_it_exits() {
    let f = Fixture::new(&[sn("A", ";a", "a")]);
    let backup = f.other_backup();
    let mut agent = LockHolder::new(&f.agent_lock(), true, false);
    let mut writer = LockHolder::new(&f.maintenance_lock(), false, false); // a CLI writer
    let log = Arc::new(Mutex::new(Vec::new()));
    let (_t, mut app) = cross_process_app(&f, Some(agent.pid()), &log, Duration::from_secs(5));
    let before = std::fs::read(f.db()).unwrap();
    let err = restore(&mut app, &backup, &f.db()).unwrap_err();
    assert!(
        err.to_string()
            .starts_with(DatabaseMaintenanceLock::BUSY_MESSAGE),
        "{err}"
    );
    assert_eq!(
        delete_all(&mut app, false, false, &f.dir()),
        [format!(
            "{} Nothing was deleted.",
            DatabaseMaintenanceLock::BUSY_MESSAGE
        )]
    );
    assert!(values(&log).is_empty() && agent.is_running()); // the agent was never asked to stop
    assert_eq!(std::fs::read(f.db()).unwrap(), before);
    assert_eq!(f.kept_files(), 0);

    writer.stop();
    restore(&mut app, &backup, &f.db()).unwrap();
    assert!(agent.wait_exited_from_sigterm());
    assert_eq!(shortcuts(&f.db()), [";b"]);
    assert!(delete_all(&mut app, false, false, &f.dir()).is_empty());
    assert!(!f.dir().exists());
}

#[test]
fn cross_process_maintenance_in_progress_blocks_maintenance_and_writers() {
    let f = Fixture::new(&[sn("A", ";a", "a")]);
    let backup = f.other_backup();
    let mut agent = LockHolder::new(&f.agent_lock(), true, false);
    let mut restorer = LockHolder::new(&f.maintenance_lock(), true, false); // a CLI restore in progress
    let log = Arc::new(Mutex::new(Vec::new()));
    let (_t, mut app) = cross_process_app(&f, Some(agent.pid()), &log, Duration::from_secs(5));
    let before = std::fs::read(f.db()).unwrap();
    let err = restore(&mut app, &backup, &f.db()).unwrap_err();
    assert!(
        err.to_string()
            .starts_with(DatabaseMaintenanceLock::BUSY_MESSAGE),
        "{err}"
    );
    assert_eq!(
        delete_all(&mut app, false, false, &f.dir()),
        [format!(
            "{} Nothing was deleted.",
            DatabaseMaintenanceLock::BUSY_MESSAGE
        )]
    );
    assert_eq!(
        SnippetStore::open(f.db()).err(),
        Some(StoreError::Conflict(
            DatabaseMaintenanceLock::BUSY_MESSAGE.into()
        ))
    );
    assert!(values(&log).is_empty() && agent.is_running());
    assert_eq!(std::fs::read(f.db()).unwrap(), before);
    assert_eq!(f.kept_files(), 0);

    restorer.stop();
    assert_eq!(shortcuts(&f.db()), [";a"]); // writers open again, integrity ok
    restore(&mut app, &backup, &f.db()).unwrap();
    let reader = SnippetStore::open_mode(f.db(), OpenMode::ReadOnly).unwrap();
    let after: Vec<String> = reader
        .all()
        .unwrap()
        .into_iter()
        .map(|s| s.shortcut)
        .collect();
    assert_eq!(after, [";b"]);
}

// MARK: forms through the app model

struct OneRequest(keyloom_ipc::agent::FormRequest);

impl keyloom_appmodel::forms::FormTransport for OneRequest {
    fn pending_form(&self) -> Option<keyloom_ipc::agent::FormRequest> {
        Some(self.0.clone())
    }
    fn submit_form(
        &self,
        _: &str,
        _: serde_json::Value,
    ) -> Option<keyloom_appmodel::forms::FormReply> {
        None
    }
    fn cancel_form(&self, _: &str) -> Option<bool> {
        Some(true)
    }
}

#[test]
fn pending_forms_are_fetched_off_the_main_thread() {
    let f = Fixture::new(&[]);
    let (_t, mut app) = model(no_control(), &f.db());
    let source = "Hi {field:name|required}";
    let fields = keyloom_templates::TemplateCompiler::compile(source)
        .unwrap()
        .fields;
    let request = keyloom_ipc::agent::FormRequest {
        id: "r1".into(),
        shortcut: ";hi".into(),
        title: ";hi".into(),
        template_source: source.into(),
        fields: serde_json::to_value(&fields).unwrap(),
        created_at: Utc::now(),
        expires_at: Utc::now() + chrono::Duration::seconds(120),
    };
    let transport: Arc<dyn keyloom_appmodel::forms::FormTransport> = Arc::new(OneRequest(request));
    app.forms = FormCoordinator::new(move || Some(transport.clone()), f.db());
    app.check_pending_forms();
    assert!(app.forms.session().is_none()); // nothing applied until the main loop pumps
    let start = Instant::now();
    while app.forms.session().is_none() && start.elapsed() < WAIT {
        app.pump();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(app.forms.session().map(|s| s.id.as_str()), Some("r1"));
}
