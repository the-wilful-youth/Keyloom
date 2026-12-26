//! App-wide state that outlives windows (port of `AppModel.swift`): settings, forms, sync, updates, actions handed from
//! the tray or menu to the main window (which may not be open yet), unsaved-work protection on quit, automatic backups
//! and the coordinated data operations (restore, Delete All, archive transfers).
//!
//! # Threading
//!
//! `AppModel` is owned by the GTK main thread, like the Swift `@MainActor` class. It uses the pattern of
//! `sync_coordinator`: blocking steps (waiting for the agent to exit, SQLite restore, deleting the data folder, archive
//! work) run on worker threads; each step sends a continuation back on a channel and calls the [`Waker`]. The GTK
//! layer installs a waker (`set_waker`) that schedules [`AppModel::pump`] on its main loop; `pump` also pumps the
//! embedded `AgentMonitor`, `SyncCoordinator` and `UpdateChecker`, runs continuations, then calls the change observer.
//! Operations
//! report their result through a `done` callback called from `pump` on the main thread. Tests call
//! [`AppModel::wait_until_idle`].
//!
//! A data operation never runs concurrently with another one in this process (`data_operation`), and never while
//! another cooperating process maintains the database (the cross-process `DatabaseMaintenanceLock`).

use std::any::Any;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use keyloom_core::{Paths, ValidationError};
use keyloom_service::AgentService;
use keyloom_storage::{
    ChangeNotification, DatabaseMaintenanceLock, LockMode, SnippetStore, TestIsolation,
};

use crate::agent_monitor::AgentMonitor;
use crate::auto_backup::AutoBackup;
use crate::data_services::LocalData;
use crate::editor::EditorModel;
use crate::forms::{AgentFormTransport, FormCoordinator, FormTransport};
use crate::library::DataOperationLock;
use crate::settings::AppSettings;
use crate::sync_coordinator::{SyncCoordinator, Waker};
use crate::update_checker::UpdateChecker;
use crate::user_message::{AppError, UserMessage};
use crate::whats_new::{Entry, WhatsNew};

pub const BUSY_MESSAGE: &str =
    "Another data operation is still running. Try again when it has finished.";
pub const ISOLATION_MESSAGE: &str = "Delete All is blocked because test isolation is active: this session uses a disposable test library. Nothing was deleted, and your real library, background agent, login items and sync key were not modified.";
pub const AGENT_NOT_STOPPED_MESSAGE: &str = "Keyloom couldn't confirm that the expansion agent has exited, so nothing was changed. Run “keyloom agent stop” (or log out and back in), then try again.";
pub const REGISTRATION_BUSY_MESSAGE: &str =
    "A login-item change is still in progress, so nothing was changed. Try again in a moment.";

/// How often the app checks whether an automatic backup is due (an hourly timer while it runs).
/// shortcut: backups missed while Keyloom is quit are caught up at the next launch; upgrade to a systemd user timer if
/// that's not enough.
pub const AUTO_BACKUP_CHECK_INTERVAL: Duration = Duration::from_secs(3600);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PendingAction {
    NewSnippet,
    Search,
}

/// A data operation in progress.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DataOperation {
    Restoring,
    DeletingAllData,
    TransferringArchive,
}

/// What restore and Delete All need from the agent and systemd. Injectable, so tests never touch systemd, the real
/// agent lock or the real agent. Every closure may block (systemctl, ≤ 5 s): they are only called on worker threads.
#[allow(clippy::type_complexity)]
pub struct DataOperationControl {
    /// The agent's single-instance lock if no agent process holds it (`DatabaseMaintenanceLock::try_hold_agent_lock`).
    pub hold_agent_lock: Box<dyn Fn() -> Option<DatabaseMaintenanceLock> + Send + Sync>,
    pub stop: Box<dyn Fn() + Send + Sync>,
    pub can_manage_login_items: Box<dyn Fn() -> bool + Send + Sync>,
    /// Turns off "start expansion at login" (the agent's systemd user unit).
    pub uninstall_login_items: Box<dyn Fn() -> Result<(), String> + Send + Sync>,
    pub notify_change: Box<dyn Fn() + Send + Sync>,
    /// AgentMonitor's pending registration changes (systemctl enable/disable in flight) have finished; false = still
    /// busy after a bounded wait (`AgentMonitor::registration_waiter` in `live`).
    pub wait_for_registration_changes: Box<dyn Fn() -> bool + Send + Sync>,
}

impl DataOperationControl {
    /// The real agent: systemd user unit, real agent lock, change notification on the agent socket, and the agent
    /// monitor's registration barrier (`AgentMonitor::registration_waiter`).
    pub fn live(wait_for_registration_changes: impl Fn() -> bool + Send + Sync + 'static) -> Self {
        DataOperationControl {
            hold_agent_lock: Box::new(|| {
                DatabaseMaintenanceLock::try_hold_agent_lock(
                    &DatabaseMaintenanceLock::agent_lock_path(),
                )
            }),
            stop: Box::new(|| {
                let _ = AgentService::system().stop();
            }),
            can_manage_login_items: Box::new(|| AgentService::system().is_installed()),
            uninstall_login_items: Box::new(|| {
                AgentService::system()
                    .set_start_at_login(false)
                    .map_err(|e| e.message)
            }),
            notify_change: Box::new(ChangeNotification::post),
            wait_for_registration_changes: Box::new(wait_for_registration_changes),
        }
    }
}

/// The quit alert's texts, when quitting would lose edits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuitPrompt {
    pub message: &'static str,
    pub informative: &'static str,
}

/// What the app does at launch (`applicationDidFinishLaunching`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Startup {
    /// Show the What's New window with this entry (already marked as seen).
    pub whats_new: Option<Entry>,
    /// False for a login launch (tray only, no main window).
    pub show_main_window: bool,
}

type Continuation = Box<dyn FnOnce(&mut AppModel) + Send>;
type Finish = Box<dyn FnOnce(&mut AppModel, Box<dyn Any + Send>)>;

/// The locks Delete All holds between its steps (folder, agent), held for their `Drop`.
type HeldLocks = (DatabaseMaintenanceLock, DatabaseMaintenanceLock);

pub struct AppModel {
    pub settings: AppSettings,
    pub pending_action: Option<PendingAction>,
    /// Set by the main window while its editor has unsaved changes (checked on quit).
    pub has_unsaved_changes: bool,
    /// An unsaved draft kept in memory when the main window closes, restored when it reopens. Never written to disk.
    pub stashed_draft: Option<EditorModel>,
    /// The background agent's status and lifecycle (systemd user unit).
    pub agent: AgentMonitor,
    /// Interactive forms requested by the agent.
    pub forms: FormCoordinator,
    /// Optional end-to-end encrypted sync, run by the app only while it is running.
    pub sync: SyncCoordinator,
    /// "Check for Updates…" (menu and Settings → About share one state).
    pub updates: UpdateChecker,
    /// The last automatic backup's failure, shown in Settings; None after a success.
    pub auto_backup_error: Option<String>,
    /// How long restore and Delete All wait for the agent to exit before giving up (and changing nothing).
    pub agent_stop_timeout: Duration,
    data_operation: Option<DataOperation>,
    /// `is_replacing_local_data`, readable by the agent monitor's workers (agent changes are refused meanwhile).
    replacing: Arc<AtomicBool>,
    control: Arc<DataOperationControl>,
    /// `TestIsolation::is_active`; injectable so tests never depend on the real marker.
    is_test_isolated: Box<dyn Fn() -> bool>,
    tx: Sender<Continuation>,
    rx: Receiver<Continuation>,
    waker: Waker,
    finish: Option<Finish>,
    on_change: Option<Box<dyn FnMut()>>,
}

impl std::fmt::Debug for AppModel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppModel")
            .field("data_operation", &self.data_operation)
            .field("has_unsaved_changes", &self.has_unsaved_changes)
            .finish_non_exhaustive()
    }
}

/// Asks systemd to stop the agent, then waits (bounded) until its single-instance lock can be taken: proof that no
/// agent process is alive, whoever started it. Neither systemd's state nor a PID is trusted. Returns the held lock,
/// which keeps any restarted agent from running until it is released; None = not proven (timeout). Blocking.
fn stop_agent(
    control: &DataOperationControl,
    timeout: Duration,
) -> Option<DatabaseMaintenanceLock> {
    if let Some(held) = (control.hold_agent_lock)() {
        return Some(held);
    }
    (control.stop)();
    let deadline = Instant::now() + timeout;
    loop {
        std::thread::sleep(Duration::from_millis(100));
        if let Some(held) = (control.hold_agent_lock)() {
            return Some(held);
        }
        if Instant::now() >= deadline {
            return None;
        }
    }
}

fn validation(message: impl Into<String>) -> AppError {
    ValidationError(message.into()).into()
}

impl AppModel {
    pub fn new(
        settings: AppSettings,
        mut agent: AgentMonitor,
        forms: FormCoordinator,
        sync: SyncCoordinator,
        updates: UpdateChecker,
        control: DataOperationControl,
        is_test_isolated: Box<dyn Fn() -> bool>,
    ) -> Self {
        let (tx, rx) = mpsc::channel::<Continuation>();
        let replacing = Arc::new(AtomicBool::new(false));
        let flag = replacing.clone();
        agent.set_database_maintenance_check(Arc::new(move || flag.load(Ordering::SeqCst)));
        let became_running = tx.clone();
        // A form may have been waiting while the agent (re)started; the waker set later covers this sender too.
        agent.set_on_became_running(move || {
            let _ = became_running.send(Box::new(|m: &mut AppModel| m.check_pending_forms()));
        });
        AppModel {
            settings,
            pending_action: None,
            has_unsaved_changes: false,
            stashed_draft: None,
            agent,
            forms,
            sync,
            updates,
            auto_backup_error: None,
            agent_stop_timeout: Duration::from_secs(5),
            data_operation: None,
            replacing,
            control: Arc::new(control),
            is_test_isolated,
            tx,
            rx,
            waker: Arc::new(|| {}),
            finish: None,
            on_change: None,
        }
    }

    /// The app's model: real settings, database, agent socket, systemd, sync and update checker.
    pub fn system() -> Self {
        let socket = Paths::resolve().agent_socket();
        let forms = FormCoordinator::new(
            move || {
                // No socket: the agent isn't running (submit then says so instead of timing out).
                socket.exists().then(|| {
                    Arc::new(AgentFormTransport::new(socket.clone())) as Arc<dyn FormTransport>
                })
            },
            SnippetStore::default_path(),
        );
        let agent = AgentMonitor::system();
        let control = DataOperationControl::live(agent.registration_waiter());
        Self::new(
            AppSettings::standard(),
            agent,
            forms,
            SyncCoordinator::system(),
            UpdateChecker::system(),
            control,
            Box::new(TestIsolation::is_active),
        )
    }

    /// Schedules `pump` on the GTK main loop; also given to the agent monitor, the sync coordinator and the update
    /// checker.
    pub fn set_waker(&mut self, waker: Waker) {
        self.agent.set_waker(waker.clone());
        self.sync.set_waker(waker.clone());
        self.updates.set_waker(waker.clone());
        self.waker = waker;
    }

    /// Called after `pump` changed something.
    pub fn set_on_change(&mut self, f: impl FnMut() + 'static) {
        self.on_change = Some(Box::new(f));
    }

    pub fn data_operation(&self) -> Option<DataOperation> {
        self.data_operation
    }

    pub fn is_replacing_local_data(&self) -> bool {
        matches!(
            self.data_operation,
            Some(DataOperation::Restoring | DataOperation::DeletingAllData)
        )
    }

    // MARK: windows and quitting

    /// Quitting would lose edits: in the open editor, or a draft stashed when the window closed (memory only).
    pub fn needs_quit_confirmation(&self) -> bool {
        self.has_unsaved_changes || self.stashed_draft.as_ref().is_some_and(|d| d.is_dirty())
    }

    /// The alert to show before quitting, or None to quit now.
    pub fn quit_prompt(&self) -> Option<QuitPrompt> {
        self.needs_quit_confirmation().then_some(QuitPrompt {
            message: "Quit with unsaved changes?",
            informative: if self.has_unsaved_changes {
                "The snippet you're editing hasn't been saved."
            } else {
                "A snippet you were editing when you closed the window hasn't been saved. Open Keyloom to save it."
            },
        })
    }

    /// Without a tray icon, closing the last window quits the app (the agent keeps expanding).
    pub fn quits_when_last_window_closes(&self) -> bool {
        !self.settings.show_menu_bar_icon()
    }

    /// The main window closed: a dirty editor is kept in memory only.
    pub fn main_window_closed(&mut self, editor: Option<EditorModel>) {
        if let Some(e) = editor.filter(|e| e.is_dirty()) {
            self.stashed_draft = Some(e);
        }
        self.has_unsaved_changes = false;
    }

    /// The main window opened: the stashed draft to restore, if any.
    pub fn main_window_opened(&mut self) -> Option<EditorModel> {
        self.stashed_draft.take()
    }

    pub fn take_pending_action(&mut self) -> Option<PendingAction> {
        self.pending_action.take()
    }

    /// Launch: What's New (quiet for a login launch: shown the next time the app is opened) and whether to show the
    /// main window. Then the GTK layer starts the timers (`AUTO_BACKUP_CHECK_INTERVAL`, the update checker's daily
    /// check) and calls `forms.check_pending` and `sync.activate`.
    pub fn startup(&mut self, current_version: &str, launched_at_login: bool) -> Startup {
        let defaults = self.settings.defaults().clone();
        let whats_new = match WhatsNew::pending(current_version, &defaults) {
            Some(entry) if !launched_at_login => {
                WhatsNew::mark_seen(current_version, &defaults);
                Some(entry)
            }
            Some(_) => None,
            None => {
                WhatsNew::mark_seen(current_version, &defaults);
                None
            }
        };
        Startup {
            whats_new,
            show_main_window: !launched_at_login,
        }
    }

    // MARK: pumping

    /// Applies finished background work (own steps, sync, updates). Returns whether anything changed.
    pub fn pump(&mut self) -> bool {
        let mut any = false;
        loop {
            let mut progressed = self.agent.pump();
            progressed |= self.sync.pump();
            progressed |= self.updates.pump();
            while let Ok(step) = self.rx.try_recv() {
                step(self);
                progressed = true;
            }
            if !progressed {
                break;
            }
            any = true;
        }
        if any {
            if let Some(f) = self.on_change.as_mut() {
                f();
            }
        }
        any
    }

    /// Pumps until no data operation is running (tests). False on timeout.
    pub fn wait_until_idle(&mut self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            self.pump();
            if self.data_operation.is_none() && self.finish.is_none() {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Runs `work` on a worker thread, then `then` on the main thread (from `pump`). False if no thread could be
    /// started (nothing runs).
    fn try_worker<R: Send + 'static>(
        &self,
        work: impl FnOnce() -> R + Send + 'static,
        then: impl FnOnce(&mut AppModel, R) + Send + 'static,
    ) -> bool {
        let tx = self.tx.clone();
        let wake = self.waker.clone();
        std::thread::Builder::new()
            .name("keyloom-data".into())
            .spawn(move || {
                let result = work();
                let _ = tx.send(Box::new(move |m: &mut AppModel| then(m, result)));
                wake();
            })
            .is_ok()
    }

    /// `try_worker` for a data operation's step: without a thread the operation fails on the next pump instead of
    /// hanging.
    fn on_worker<R: Send + 'static>(
        &self,
        work: impl FnOnce() -> R + Send + 'static,
        then: impl FnOnce(&mut AppModel, R) + Send + 'static,
    ) {
        if !self.try_worker(work, then) {
            let message = "Keyloom couldn't start a background task.".to_owned();
            let _ = self
                .tx
                .send(Box::new(move |m: &mut AppModel| m.fail_operation(message)));
            (self.waker)();
        }
    }

    /// Queues `step` for the next pump (from a callback that can't reach the model directly).
    fn sender(&self) -> impl Fn(Continuation) + 'static {
        let tx = self.tx.clone();
        let wake = self.waker.clone();
        move |step| {
            let _ = tx.send(step);
            wake();
        }
    }

    fn start(&mut self, op: DataOperation, finish: Finish) {
        self.data_operation = Some(op);
        self.replacing
            .store(self.is_replacing_local_data(), Ordering::SeqCst);
        self.finish = Some(finish);
    }

    /// Ends the running operation and hands `value` to its `done`.
    fn complete(&mut self, value: Box<dyn Any + Send>) {
        self.data_operation = None;
        self.replacing.store(false, Ordering::SeqCst);
        if let Some(finish) = self.finish.take() {
            finish(self, value);
        }
    }

    fn fail_operation(&mut self, message: String) {
        let value: Box<dyn Any + Send> = match self.data_operation {
            Some(DataOperation::DeletingAllData) => Box::new(vec![message]),
            _ => Box::new(Err::<PathBuf, AppError>(validation(message))),
        };
        // Restore's finish ends sync maintenance itself; Delete All's steps do it before completing.
        if self.data_operation == Some(DataOperation::DeletingAllData)
            && self.sync.is_maintaining_database()
        {
            self.sync.end_database_maintenance();
        }
        self.complete(value);
    }

    // MARK: forms

    /// Fetches the agent's waiting form request without blocking the main thread (launch, agent became running,
    /// window closed). Agent events (`Reply::PresentForm`) go straight to `forms.present`.
    pub fn check_pending_forms(&mut self) {
        let (Some(token), Some(transport)) = (self.forms.begin_check(), self.forms.transport())
        else {
            return;
        };
        self.try_worker(
            move || transport.pending_form(),
            move |m, request| {
                m.forms.finish_check(token, request, Utc::now(), false);
            },
        );
    }

    // MARK: archive work and automatic backups

    /// Runs archive work (import, export, backup) off the main thread, not overlapping an in-process restore or
    /// deletion. Refused (with `BUSY_MESSAGE`) while another data operation runs.
    pub fn begin_archive_operation<T: Send + 'static>(
        &mut self,
        work: impl FnOnce() -> Result<T, AppError> + Send + 'static,
        done: impl FnOnce(&mut AppModel, Result<T, AppError>) + 'static,
    ) -> Result<(), AppError> {
        if self.data_operation.is_some() {
            return Err(validation(BUSY_MESSAGE));
        }
        self.start(
            DataOperation::TransferringArchive,
            Box::new(move |m, value| {
                let result = value
                    .downcast::<Result<T, AppError>>()
                    .map(|b| *b)
                    .unwrap_or_else(|_| Err(validation("internal error: unexpected result")));
                done(m, result);
            }),
        );
        self.on_worker(work, |m, result| m.complete(Box::new(result)));
        Ok(())
    }

    /// Starts a backup if one is due and nothing else is using the data (busy: skipped, retried on the next check).
    /// Returns whether one started. The result lands in `settings.last_auto_backup` / `auto_backup_error`.
    pub fn run_auto_backup_if_due(&mut self, now: DateTime<Utc>, store: &Path) -> bool {
        let frequency = self.settings.auto_backup_frequency();
        let Some(folder) = self.settings.auto_backup_folder() else {
            return false;
        };
        if !AutoBackup::is_due(self.settings.last_auto_backup(), now, frequency)
            || self.data_operation.is_some()
        {
            return false;
        }
        let keep = self.settings.auto_backup_keep();
        let store = store.to_path_buf();
        self.begin_archive_operation(
            move || AutoBackup::run(Path::new(&folder), keep, now, &store),
            move |m, result| match result {
                Ok(_) => {
                    m.settings.set_last_auto_backup(Some(now));
                    m.auto_backup_error = None;
                }
                Err(e) => m.auto_backup_error = Some(UserMessage::text(e.as_ref())),
            },
        )
        .is_ok()
    }

    // MARK: restore

    /// Validates the backup first, then takes the cross-process lock and proves the agent has exited, and only then
    /// replaces the database off the main thread (the store revalidates the backup before installing it). `done` gets
    /// the kept previous file. Refused at once (Err) while another data operation runs.
    pub fn begin_restore(
        &mut self,
        backup: &Path,
        store: &Path,
        done: impl FnOnce(&mut AppModel, Result<PathBuf, AppError>) + 'static,
    ) -> Result<(), AppError> {
        if self.data_operation.is_some() || !DataOperationLock::acquire(store) {
            return Err(validation(BUSY_MESSAGE));
        }
        let lock_path = store.to_path_buf();
        self.start(
            DataOperation::Restoring,
            Box::new(move |m, value| {
                DataOperationLock::release(&lock_path);
                m.sync.end_database_maintenance();
                let result = value
                    .downcast::<Result<PathBuf, AppError>>()
                    .map(|b| *b)
                    .unwrap_or_else(|_| Err(validation("internal error: unexpected result")));
                done(m, result);
            }),
        );
        let (backup, store) = (backup.to_path_buf(), store.to_path_buf());
        let isolated = (self.is_test_isolated)();
        let control = self.control.clone();
        let timeout = self.agent_stop_timeout;
        let send = self.sender();
        self.sync.begin_database_maintenance(move |_| {
            send(Box::new(move |m: &mut AppModel| {
                m.on_worker(
                    move || Self::restore_steps(&control, &backup, &store, isolated, timeout),
                    |m, result| m.complete(Box::new(result)),
                );
            }));
        });
        Ok(())
    }

    fn restore_steps(
        control: &DataOperationControl,
        backup: &Path,
        store: &Path,
        isolated: bool,
        timeout: Duration,
    ) -> Result<PathBuf, AppError> {
        if !isolated {
            if !(control.wait_for_registration_changes)() {
                return Err(validation(REGISTRATION_BUSY_MESSAGE));
            }
            SnippetStore::validate_backup(backup)?;
        }
        let Some(folder_lock) =
            DatabaseMaintenanceLock::try_acquire_for_database(store, LockMode::Exclusive)?
        else {
            return Err(validation(format!(
                "{} The library was left intact.",
                DatabaseMaintenanceLock::BUSY_MESSAGE
            )));
        };
        let agent_lock = if isolated {
            None
        } else {
            match stop_agent(control, timeout) {
                Some(held) => Some(held),
                None => return Err(validation(AGENT_NOT_STOPPED_MESSAGE)),
            }
        };
        let kept = SnippetStore::restore(backup, store)?;
        drop((folder_lock, agent_lock));
        (control.notify_change)();
        Ok(kept)
    }

    // MARK: Delete All

    /// "Delete All Local Data" after the user confirmed. Nothing is changed until every precondition holds:
    /// 1. no login-item change is in flight;
    /// 2. in-app sync is drained;
    /// 3. no other cooperating process maintains the folder (cross-process lock);
    /// 4. the agent has provably exited, and its instance lock is held so systemd can't restart it meanwhile.
    ///
    /// Only then are login items, the sync key and the folder removed. A failed precondition leaves everything as it
    /// was. Blocked entirely under test isolation. Refusals come back at once (Err); otherwise `done` gets the problems
    /// (empty = everything removed).
    pub fn begin_delete_all(
        &mut self,
        remove_sync_key: bool,
        remove_login_items: bool,
        directory: &Path,
        done: impl FnOnce(&mut AppModel, Vec<String>) + 'static,
    ) -> Result<(), Vec<String>> {
        if (self.is_test_isolated)() {
            return Err(vec![ISOLATION_MESSAGE.into()]);
        }
        if self.data_operation.is_some() || !DataOperationLock::acquire(directory) {
            return Err(vec![BUSY_MESSAGE.into()]);
        }
        let dir = directory.to_path_buf();
        let lock_path = dir.clone();
        self.start(
            DataOperation::DeletingAllData,
            Box::new(move |m, value| {
                DataOperationLock::release(&lock_path);
                let problems = value
                    .downcast::<Vec<String>>()
                    .map(|b| *b)
                    .unwrap_or_default();
                done(m, problems);
            }),
        );
        let control = self.control.clone();
        let timeout = self.agent_stop_timeout;
        self.on_worker(
            {
                let control = control.clone();
                move || (control.wait_for_registration_changes)()
            },
            move |m, registered| {
                if !registered {
                    m.complete(Box::new(vec![REGISTRATION_BUSY_MESSAGE.to_owned()]));
                    return;
                }
                let send = m.sender();
                m.sync.begin_database_maintenance(move |_| {
                    send(Box::new(move |m: &mut AppModel| {
                        m.on_worker(
                            move || {
                                Self::delete_preconditions(
                                    &control,
                                    &dir,
                                    remove_login_items,
                                    timeout,
                                )
                                .map(|(locks, managed, problems)| (locks, managed, problems, dir))
                            },
                            move |m, result| match result {
                                Err(problems) => {
                                    m.sync.end_database_maintenance();
                                    m.complete(Box::new(problems));
                                }
                                Ok((locks, managed, problems, dir)) => m.delete_with_locks(
                                    locks,
                                    managed,
                                    problems,
                                    remove_sync_key,
                                    dir,
                                ),
                            },
                        );
                    }));
                });
            },
        );
        Ok(())
    }

    /// Worker: folder lock, proof the agent exited, login items. Err = abort with these problems (nothing changed).
    /// Ok: the held locks, whether login items were managed, and the problems so far.
    fn delete_preconditions(
        control: &DataOperationControl,
        dir: &Path,
        remove_login_items: bool,
        timeout: Duration,
    ) -> Result<(HeldLocks, bool, Vec<String>), Vec<String>> {
        let folder = match DatabaseMaintenanceLock::try_acquire_for_folder(dir, LockMode::Exclusive)
        {
            Ok(Some(lock)) => lock,
            Ok(None) => {
                return Err(vec![format!(
                    "{} Nothing was deleted.",
                    DatabaseMaintenanceLock::BUSY_MESSAGE
                )]);
            }
            Err(e) => {
                return Err(vec![format!(
                    "Keyloom couldn't lock its data folder, so nothing was deleted: {}",
                    UserMessage::text(&e)
                )]);
            }
        };
        let Some(agent) = stop_agent(control, timeout) else {
            return Err(vec![AGENT_NOT_STOPPED_MESSAGE.into()]);
        };
        let mut problems = Vec::new();
        let managed = remove_login_items && (control.can_manage_login_items)();
        if managed {
            // The agent has exited and can't start again while its lock is held, so disabling it can't race a restart.
            if let Err(e) = (control.uninstall_login_items)() {
                problems.push(format!("Login items: {e}"));
            }
        }
        Ok(((folder, agent), managed, problems))
    }

    /// Main thread, preconditions held: "Open at login", the sync key, then the folder (worker).
    fn delete_with_locks(
        &mut self,
        locks: HeldLocks,
        managed_login_items: bool,
        mut problems: Vec<String>,
        remove_sync_key: bool,
        dir: PathBuf,
    ) {
        if managed_login_items {
            self.agent.refresh_registration();
            self.settings.refresh_open_at_login();
            if self.settings.open_at_login() {
                if let Err(e) = self.settings.set_open_at_login(false) {
                    problems.push(format!("Open at login: {e}"));
                }
            }
        }
        if let Err(e) = self.sync.disable(remove_sync_key) {
            problems.push(format!("Sync key: {}", UserMessage::text(&e)));
        }
        let control = self.control.clone();
        self.on_worker(
            move || {
                let erased = LocalData::erase(&dir);
                drop(locks);
                (control.notify_change)(); // open windows reopen their (now new, empty) database
                erased
            },
            move |m, erased| {
                if let Err(e) = erased {
                    problems.push(UserMessage::text(&e));
                }
                m.sync.end_database_maintenance();
                m.complete(Box::new(problems));
            },
        );
    }
}
