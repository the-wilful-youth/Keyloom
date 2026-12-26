//! What the app knows about the background agent, and its lifecycle (port of `AgentMonitor.swift`).
//!
//! Status comes from events only: the agent's state file (`$XDG_RUNTIME_DIR/keyloom/agent-state.json`, watched with
//! inotify; macOS: a Darwin notification) and a pidfd on the published pid, so a crash is noticed too (macOS: a
//! process-exit source). Details (layout, focus backend, live listen/type state) come from the agent socket on demand
//! (window or settings appearing, user actions), never on a timer. Start, stop, restart and start at login go through
//! `keyloom-service` (`systemctl --user`), each refused first under test isolation (`keyloom_core::isolation`).
//!
//! The macOS permission screen becomes the Linux onboarding checks (`onboarding_rows`): keyloom-inputd active, the
//! agent connected (keys arrive, typing works), the keyboard layout it detected, and the focused-app backend ("unknown"
//! on GNOME Wayland, which is a warning, not a blocker).
//!
//! Threading: the pattern of `sync_coordinator`. systemctl calls run on one serial worker (`service`, Swift's
//! `serviceQueue`), so the order the UI issued them is kept: a start or stop clicked while the launch reconcile runs
//! acts after it, and a Stop clicked before a queued start or restart runs wins (B5-2). Socket requests run on a
//! second worker (`ipc`) so a status query never waits behind a 3 s start. Results reach the model through `pump`.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use keyloom_core::{AgentStateFile, AgentStatus, Paths, isolation};
use keyloom_ipc::agent::{AgentClient, REQUEST_TIMEOUT, Reply, Request, StatusReply};
use keyloom_service::{
    AgentService, AgentState, CommandRunner, InputdState, ReconcileResult,
    VERSION_MISMATCH_MESSAGE, describe,
};
use keyloom_storage::TestIsolation;

use crate::sync_coordinator::{SerialQueue, Waker};

/// The agent's live details (macOS `Details`, plus what the Linux onboarding shows).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Details {
    pub snippet_count: usize,
    pub generation: u64,
    pub listen: bool,
    pub post: bool,
    pub paused: bool,
    pub agent_version: String,
    /// XKB layout in use and where it came from (`setting`, `gnome`, `kde`, `x11`, `environment`, `default`).
    pub layout: String,
    pub layout_source: String,
    /// `x11`, `wlroots`, `kde` or `unknown`.
    pub focus_backend: String,
    pub paste_available: bool,
}

impl From<StatusReply> for Details {
    fn from(r: StatusReply) -> Self {
        Details {
            snippet_count: r.snippet_count,
            generation: r.generation,
            listen: r.listen,
            post: r.post,
            paused: r.paused,
            agent_version: r.agent_version,
            layout: r.layout,
            layout_source: r.layout_source,
            focus_backend: r.focus_backend,
            paste_available: r.paste_available,
        }
    }
}

/// The agent unit as systemd sees it (macOS: the SMAppService registration and login item).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Registration {
    /// The unit is installed (by the package).
    pub installed: bool,
    /// Enabled: it starts at login.
    pub starts_at_login: bool,
    /// The user masked it (macOS: turned off in Login Items).
    pub masked: bool,
    /// The login state for Settings.
    pub login_description: String,
}

/// The systemctl calls behind start, stop, restart, start at login and the update reconcile; tests replace them so no
/// real unit is touched. Called on the service worker.
pub trait AgentControl: Send + Sync {
    fn start(&self) -> AgentState;
    fn stop(&self);
    fn restart(&self) -> AgentState;
    fn set_start_at_login(&self, on: bool) -> Result<(), String>;
    fn registration(&self) -> Registration;
    fn reconcile(&self) -> Result<ReconcileResult, String>;
    fn inputd_state(&self) -> InputdState;
}

impl<R: CommandRunner + Send + Sync> AgentControl for AgentService<R> {
    fn start(&self) -> AgentState {
        AgentService::start(self)
    }
    fn stop(&self) {
        let _ = AgentService::stop(self);
    }
    fn restart(&self) -> AgentState {
        AgentService::restart(self)
    }
    fn set_start_at_login(&self, on: bool) -> Result<(), String> {
        AgentService::set_start_at_login(self, on).map_err(|e| e.message)
    }
    fn registration(&self) -> Registration {
        match self.unit() {
            Ok(u) => Registration {
                installed: u.is_installed(),
                starts_at_login: u.is_enabled(),
                masked: u.is_masked(),
                login_description: describe(&u),
            },
            Err(e) => Registration {
                login_description: e.message,
                ..Registration::default()
            },
        }
    }
    fn reconcile(&self) -> Result<ReconcileResult, String> {
        AgentService::reconcile(self).map_err(|e| e.message)
    }
    fn inputd_state(&self) -> InputdState {
        AgentService::inputd_state(self)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkError {
    /// Not running, no answer in time, or the socket refused us.
    Unavailable,
    /// The agent speaks another protocol version: one from before an update is still running.
    ProtocolMismatch,
}

/// Requests to the running agent over its socket; tests count calls with a fake. Called on the ipc worker.
pub trait AgentLink: Send + Sync {
    fn status(&self) -> Result<StatusReply, LinkError>;
    fn set_paused(&self, paused: bool) -> Result<bool, LinkError>;
}

/// One short-lived connection per request (handshake, one call, close), so none can go stale.
pub struct SocketLink {
    pub socket: PathBuf,
}

impl SocketLink {
    fn call(&self, request: Request) -> Result<Reply, LinkError> {
        let mut client = AgentClient::connect(&self.socket).map_err(|e| {
            if e.to_string().contains("protocol version") {
                LinkError::ProtocolMismatch
            } else {
                LinkError::Unavailable
            }
        })?;
        client
            .call(&request, REQUEST_TIMEOUT)
            .map_err(|_| LinkError::Unavailable)
    }
}

impl AgentLink for SocketLink {
    fn status(&self) -> Result<StatusReply, LinkError> {
        match self.call(Request::Status)? {
            Reply::Status(s) => Ok(s),
            _ => Err(LinkError::Unavailable),
        }
    }
    fn set_paused(&self, paused: bool) -> Result<bool, LinkError> {
        match self.call(if paused {
            Request::Pause
        } else {
            Request::Resume
        })? {
            Reply::Paused { paused } => Ok(paused),
            _ => Err(LinkError::Unavailable),
        }
    }
}

/// What the agent can do, verified from its published (and live) status: keys arrive (macOS Input Monitoring) and
/// typing works (macOS: event posting / Accessibility).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Capability {
    Shortcuts,
    Typing,
}

impl Capability {
    pub const ALL: [Capability; 2] = [Capability::Shortcuts, Capability::Typing];
}

/// Why a start from the app didn't produce a running agent (macOS `PostAccessOutcome` blockers).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartOutcome {
    /// keyloom-inputd refused the agent or isn't running (exit 77; macOS: Input Monitoring off).
    InputdRefused,
    /// The user masked the unit (macOS: background item not approved in Login Items).
    Masked,
    CouldNotStart(String),
    TimedOut,
}

impl StartOutcome {
    pub fn message(&self) -> String {
        match self {
            StartOutcome::InputdRefused => "The expansion agent can't start because Keyloom's keyboard service refused it or isn't running. Check it with `systemctl status keyloom-inputd` (start it with `sudo systemctl enable --now keyloom-inputd`), then click Turn On again.".into(),
            StartOutcome::Masked => "Expansion is turned off for your account (the agent's service is masked). Run `systemctl --user unmask keyloom-agent`, then click Turn On again.".into(),
            StartOutcome::CouldNotStart(d) => format!("The expansion agent couldn't start ({d}). Click Turn On to try again."),
            StartOutcome::TimedOut => "The expansion agent didn't start in time. Click Turn On to try again.".into(),
        }
    }

    /// Short, non-technical text for an onboarding row.
    pub fn short_message(&self) -> &'static str {
        match self {
            StartOutcome::InputdRefused => "Keyloom's keyboard service isn't available.",
            StartOutcome::Masked => "Expansion is turned off for your account.",
            _ => "Keyloom's background helper didn't start. Try again.",
        }
    }
}

/// A production side effect (agent unit, start at login) refused in a test-isolated process.
pub struct TestIsolationRefusal;

impl TestIsolationRefusal {
    pub const MESSAGE: &'static str =
        "Test isolation is active: the background agent and start at login are left unchanged.";
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OnboardingCheck {
    InputDaemon,
    Agent,
    Layout,
    FocusDetection,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckState {
    Ok,
    Checking,
    /// Expansion can't work until this is fixed.
    Problem,
    /// Works, with a limitation the user should know about.
    Warning,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnboardingRow {
    pub check: OnboardingCheck,
    pub state: CheckState,
    pub detail: String,
}

enum Msg {
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    StatusFileChanged,
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    ProcessExited(i32),
    Registration(Registration),
    Inputd(InputdState),
    Launched {
        id: u64,
        state: Option<AgentState>,
        registration: Registration,
    },
    Service {
        error: Option<String>,
        registration: Registration,
    },
    Details(Result<StatusReply, LinkError>),
    Paused(Result<bool, LinkError>),
    Tick,
}

type StartDone = Box<dyn FnOnce(&mut AgentMonitor, Option<StartOutcome>)>;

enum WaitFor {
    /// A start: running, or a fresh "inputd refused".
    Start(StartDone),
    /// A restart: a fresh published status showing it running.
    Restart(Box<dyn FnOnce(&mut AgentMonitor)>),
}

struct Waiter {
    events: u64,
    deadline: Instant,
    kind: WaitFor,
}

/// Registration changes (launch reconcile, start at login) queued on the service worker and not finished yet. A
/// reconcile can restart the agent, so destructive data operations wait for them first (macOS
/// `waitForRegistrationChanges`). Counted from the moment a change is queued, released by the worker itself, so a
/// waiter on another worker thread never depends on the main loop's `pump`.
#[derive(Default)]
struct Registrations {
    pending: Mutex<usize>,
    finished: Condvar,
}

impl Registrations {
    fn begin(self: &Arc<Self>) -> PendingRegistration {
        *self.pending.lock().unwrap_or_else(|p| p.into_inner()) += 1;
        PendingRegistration(self.clone())
    }

    /// True once nothing is pending (at once if nothing is); false after `limit`, so the caller aborts (fail closed).
    /// Any number of threads can wait; completion wakes them all, no polling.
    fn wait(&self, limit: Duration) -> bool {
        let pending = self.pending.lock().unwrap_or_else(|p| p.into_inner());
        let (pending, _) = self
            .finished
            .wait_timeout_while(pending, limit, |n| *n > 0)
            .unwrap_or_else(|p| p.into_inner());
        *pending == 0
    }
}

/// One pending registration change; finished when dropped (also if its job panics).
pub struct PendingRegistration(Arc<Registrations>);

impl Drop for PendingRegistration {
    fn drop(&mut self) {
        let mut n = self.0.pending.lock().unwrap_or_else(|p| p.into_inner());
        *n -= 1;
        if *n == 0 {
            self.0.finished.notify_all();
        }
    }
}

/// Every manual start or stop, and which came last: a Stop clicked while a start waits in the queue wins.
#[derive(Default)]
struct Requests {
    count: AtomicU64,
    last_was_start: AtomicBool,
}

pub struct AgentMonitor {
    status: AgentStatus,
    registration: Registration,
    details: Option<Details>,
    inputd: Option<InputdState>,
    pub last_error: Option<String>,
    last_start: Option<AgentState>,
    on_became_running: Option<Box<dyn FnMut()>>,
    on_change: Option<Box<dyn FnMut()>>,

    paths: Paths,
    app_version: String,
    control: Arc<dyn AgentControl>,
    link: Arc<dyn AgentLink>,
    is_test_isolated: Arc<dyn Fn() -> bool + Send + Sync>,
    maintenance: Arc<dyn Fn() -> bool + Send + Sync>,
    service: SerialQueue,
    ipc: SerialQueue,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    waker: Waker,
    outstanding: usize,
    restarted_for_mismatch: bool,
    requests: Arc<Requests>,
    start_at_login_choice: Arc<Mutex<bool>>,
    status_events: u64,
    waiters: Vec<Waiter>,
    launches: std::collections::HashMap<u64, (u64, StartDone)>,
    next_id: u64,
    watcher: Option<watch::Watcher>,
    registrations: Arc<Registrations>,
    /// How long `wait_for_registration_changes` waits before failing closed (macOS `registrationWaitLimit`).
    pub registration_wait_limit: Duration,
}

impl AgentMonitor {
    pub const DATABASE_MAINTENANCE_MESSAGE: &'static str =
        "Finish the current data operation before changing the expansion agent.";
    /// Onboarding re-checks while a fix is pending: every 5 s, for at most 60 s.
    pub const CHECK_INTERVAL: Duration = Duration::from_secs(5);
    pub const CHECK_LIMIT: Duration = Duration::from_secs(60);
    pub const START_TIMEOUT: Duration = Duration::from_secs(10);
    pub const GNOME_WAYLAND_NOTE: &'static str = "Keyloom can't tell which app is focused here (GNOME on Wayland doesn't share it), so per-app exclusions and terminal safety don't apply. Expansion works everywhere else.";

    /// The real system: `systemctl --user` and the agent socket from the environment's paths.
    pub fn system() -> Self {
        let paths = Paths::resolve();
        let link = SocketLink {
            socket: paths.agent_socket(),
        };
        AgentMonitor::new(paths, Arc::new(AgentService::system()), Arc::new(link))
            .with_isolation(Arc::new(TestIsolation::is_active))
    }

    pub fn new(paths: Paths, control: Arc<dyn AgentControl>, link: Arc<dyn AgentLink>) -> Self {
        let (tx, rx) = mpsc::channel();
        AgentMonitor {
            status: AgentStatus::default(),
            registration: Registration::default(),
            details: None,
            inputd: None,
            last_error: None,
            last_start: None,
            on_became_running: None,
            on_change: None,
            paths,
            app_version: env!("CARGO_PKG_VERSION").into(),
            control,
            link,
            is_test_isolated: Arc::new(|| false),
            maintenance: Arc::new(|| false),
            service: SerialQueue::new("keyloom-agent-service"),
            ipc: SerialQueue::new("keyloom-agent-ipc"),
            tx,
            rx,
            waker: Arc::new(|| {}),
            outstanding: 0,
            restarted_for_mismatch: false,
            requests: Arc::new(Requests {
                count: AtomicU64::new(0),
                last_was_start: AtomicBool::new(true),
            }),
            start_at_login_choice: Arc::new(Mutex::new(false)),
            status_events: 0,
            waiters: Vec::new(),
            launches: std::collections::HashMap::new(),
            next_id: 0,
            watcher: None,
            registrations: Arc::default(),
            registration_wait_limit: Duration::from_secs(75),
        }
    }

    /// `TestIsolation::is_active`; injectable so tests never depend on the real marker.
    pub fn with_isolation(mut self, f: Arc<dyn Fn() -> bool + Send + Sync>) -> Self {
        self.is_test_isolated = f;
        self
    }

    pub fn with_app_version(mut self, v: &str) -> Self {
        self.app_version = v.into();
        self
    }

    /// While the app replaces or removes the database, agent changes are refused (AppModel sets this).
    pub fn set_database_maintenance_check(&mut self, f: Arc<dyn Fn() -> bool + Send + Sync>) {
        self.maintenance = f;
    }

    pub fn set_waker(&mut self, waker: Waker) {
        self.waker = waker;
    }

    pub fn set_on_change(&mut self, f: impl FnMut() + 'static) {
        self.on_change = Some(Box::new(f));
    }

    /// Called when the agent becomes verified-running (e.g. it sent a form while the app was still launching).
    pub fn set_on_became_running(&mut self, f: impl FnMut() + 'static) {
        self.on_became_running = Some(Box::new(f));
    }

    /// App launch: watch the state file and the agent's process, read everything once, and reconcile the unit after a
    /// package upgrade.
    pub fn observe(&mut self) {
        let (tx, wake) = (self.tx.clone(), self.waker.clone());
        self.watcher = watch::Watcher::start(&self.paths, tx, wake);
        self.read_status();
        self.refresh_registration();
        self.reconcile_registration();
    }

    // MARK: state

    pub fn status(&self) -> &AgentStatus {
        &self.status
    }
    pub fn details(&self) -> Option<&Details> {
        self.details.as_ref()
    }
    pub fn registration(&self) -> &Registration {
        &self.registration
    }
    pub fn is_installed(&self) -> bool {
        self.registration.installed
    }
    pub fn starts_at_login(&self) -> bool {
        self.registration.starts_at_login
    }
    /// None until `refresh_inputd` answered.
    pub fn inputd(&self) -> Option<&InputdState> {
        self.inputd.as_ref()
    }
    pub fn is_running(&self) -> bool {
        self.status.running
    }
    pub fn is_paused(&self) -> bool {
        self.status.paused
    }
    /// What the last start from this app produced, until the agent is seen running again.
    pub fn last_start(&self) -> Option<&AgentState> {
        self.last_start.as_ref()
    }
    /// Pause and details go over the socket, available whenever the unit is installed and the agent runs.
    pub fn can_control(&self) -> bool {
        self.status.running && self.registration.installed
    }
    /// Whether the running agent may type expansions; None while it isn't running (unknown).
    pub fn typing_available(&self) -> Option<bool> {
        self.status
            .running
            .then_some(!self.status.post_event_denied)
    }

    /// The shared state model, from the published status plus the outcome of the last start.
    pub fn agent_state(&self) -> AgentState {
        Self::agent_state_for(&self.status, self.last_start.as_ref())
    }

    pub fn agent_state_for(status: &AgentStatus, last_start: Option<&AgentState>) -> AgentState {
        let published = AgentState::published(
            status.running,
            status.pid,
            status.input_monitoring_denied,
            status.crash_loop,
        );
        // The published status says nothing about a start the system refused; the last start's outcome does.
        match last_start {
            Some(last) if published == AgentState::Stopped && !last.is_running() => last.clone(),
            _ => published,
        }
    }

    /// Freedesktop icon name for the tray (macOS: the menu bar symbol).
    pub fn tray_icon_name(&self) -> &'static str {
        match (self.status.running, self.status.paused) {
            (_, true) => "media-playback-pause-symbolic",
            (false, false) => "dialog-warning-symbolic",
            (true, false) => "input-keyboard-symbolic",
        }
    }

    pub fn summary(&self) -> &'static str {
        Self::summary_for(&self.status)
    }

    /// Status line for an agent state. Pure, so it is unit-tested.
    pub fn summary_for(status: &AgentStatus) -> &'static str {
        if status.crash_loop {
            "Expansion stopped after repeated crashes"
        } else if status.input_monitoring_denied {
            "Expansion off: Keyloom's keyboard service isn't available"
        } else if !status.running {
            "Expansion agent not running"
        } else if status.paused {
            "Expansion paused"
        } else if status.post_event_denied {
            "Detecting shortcuts; typing isn't available yet"
        } else {
            "Expansion active"
        }
    }

    // MARK: onboarding (decisions are pure and unit-tested)

    /// Verified from the agent's published (and live) status only.
    pub fn is_verified(capability: Capability, status: &AgentStatus) -> bool {
        status.running
            && match capability {
                Capability::Shortcuts => !status.input_monitoring_denied,
                Capability::Typing => !status.post_event_denied,
            }
    }

    /// "Get Started" needs keyloom-inputd active and an agent that receives keys and can type.
    pub fn get_started_enabled(inputd: Option<&InputdState>, status: &AgentStatus) -> bool {
        inputd == Some(&InputdState::Active)
            && Capability::ALL
                .iter()
                .all(|c| Self::is_verified(*c, status))
    }

    /// "Turn On" is disabled while its request is in flight and once the agent is verified.
    pub fn turn_on_enabled(status: &AgentStatus, in_flight: bool) -> bool {
        !in_flight
            && !Capability::ALL
                .iter()
                .all(|c| Self::is_verified(*c, status))
    }

    /// Re-checks run only while a capability the user is fixing is still unverified.
    pub fn needs_fresh_check(pending: &HashSet<Capability>, status: &AgentStatus) -> bool {
        pending.iter().any(|c| !Self::is_verified(*c, status))
    }

    pub fn continue_checking(
        elapsed: Duration,
        pending: &HashSet<Capability>,
        status: &AgentStatus,
    ) -> bool {
        elapsed < Self::CHECK_LIMIT && Self::needs_fresh_check(pending, status)
    }

    /// "Check Again" restarts a running agent that can't type: the virtual keyboard is opened at its start.
    pub fn check_again_restarts(status: &AgentStatus) -> bool {
        status.running && status.post_event_denied
    }

    /// Shown under "Continue in Limited Mode" when setup isn't complete.
    pub fn limited_mode_note(typing_available: Option<bool>) -> Option<&'static str> {
        match typing_available {
            Some(true) => None,
            Some(false) => Some(
                "Limited Mode: shortcuts are recognised but snippets aren't inserted. Fix this later in Settings → Background Agent.",
            ),
            None => Some(
                "Limited Mode: shortcuts aren't recognised yet. Turn on expansion later in Settings → Background Agent.",
            ),
        }
    }

    pub fn onboarding_rows(&self) -> Vec<OnboardingRow> {
        Self::onboarding_rows_for(self.inputd.as_ref(), &self.status, self.details.as_ref())
    }

    /// The four onboarding checks, replacing the macOS permission rows.
    pub fn onboarding_rows_for(
        inputd: Option<&InputdState>,
        status: &AgentStatus,
        details: Option<&Details>,
    ) -> Vec<OnboardingRow> {
        use CheckState::*;
        let row = |check, state, detail: String| OnboardingRow {
            check,
            state,
            detail,
        };
        let inputd_row = match inputd {
            None => row(
                OnboardingCheck::InputDaemon,
                Checking,
                "Checking Keyloom's keyboard service…".into(),
            ),
            Some(InputdState::Active) => row(
                OnboardingCheck::InputDaemon,
                Ok,
                "Keyloom's keyboard service is running.".into(),
            ),
            Some(InputdState::Inactive(s)) => row(
                OnboardingCheck::InputDaemon,
                Problem,
                format!(
                    "Keyloom's keyboard service isn't running ({s}). Start it with `sudo systemctl enable --now keyloom-inputd`, or reinstall Keyloom."
                ),
            ),
            Some(InputdState::Unknown(d)) => row(
                OnboardingCheck::InputDaemon,
                Warning,
                format!("Couldn't check Keyloom's keyboard service: {d}"),
            ),
        };
        let agent_row = if status.crash_loop && !status.running {
            row(
                OnboardingCheck::Agent,
                Problem,
                "The expansion agent stopped after repeated crashes. Click Turn On to try again."
                    .into(),
            )
        } else if status.input_monitoring_denied {
            row(OnboardingCheck::Agent, Problem, "The expansion agent gets no keys: the keyboard service refused it or isn't running.".into())
        } else if !status.running {
            row(
                OnboardingCheck::Agent,
                Problem,
                "The expansion agent isn't running. Click Turn On.".into(),
            )
        } else if status.post_event_denied {
            row(
                OnboardingCheck::Agent,
                Problem,
                "Shortcuts are recognised, but typing isn't available yet. Click Check Again."
                    .into(),
            )
        } else {
            row(
                OnboardingCheck::Agent,
                Ok,
                "The expansion agent is running.".into(),
            )
        };
        let (layout_row, focus_row) = match details.filter(|_| status.running) {
            None => {
                let wait = "Shown once the expansion agent runs.".to_string();
                (
                    row(OnboardingCheck::Layout, Checking, wait.clone()),
                    row(OnboardingCheck::FocusDetection, Checking, wait),
                )
            }
            Some(d) => (
                if d.layout_source == "default" {
                    row(
                        OnboardingCheck::Layout,
                        Warning,
                        format!(
                            "No keyboard layout was detected, so Keyloom uses {}. Choose yours in Settings if expansions come out wrong.",
                            d.layout
                        ),
                    )
                } else {
                    row(
                        OnboardingCheck::Layout,
                        Ok,
                        format!("Keyboard layout: {} (from {}).", d.layout, d.layout_source),
                    )
                },
                if d.focus_backend == "unknown" {
                    row(
                        OnboardingCheck::FocusDetection,
                        Warning,
                        Self::GNOME_WAYLAND_NOTE.into(),
                    )
                } else {
                    row(
                        OnboardingCheck::FocusDetection,
                        Ok,
                        format!("Focused-app detection: {}.", d.focus_backend),
                    )
                },
            ),
        };
        vec![inputd_row, agent_row, layout_row, focus_row]
    }

    /// How a start's state reads to the start flow. `Starting`: keep waiting for the published status.
    pub fn launch_outcome(state: &AgentState) -> Option<StartOutcome> {
        match state {
            AgentState::Running { .. } | AgentState::Starting => None,
            AgentState::PermissionDenied => Some(StartOutcome::InputdRefused),
            AgentState::Stopped => {
                Some(StartOutcome::CouldNotStart("it stopped right away".into()))
            }
            AgentState::StartupFailed(d)
            | AgentState::Terminated(d)
            | AgentState::ReconciliationRequired(d) => Some(StartOutcome::CouldNotStart(d.clone())),
        }
    }

    /// The live answer wins over the published status, which the agent republishes only on changes.
    pub fn applying(d: &Details, status: &AgentStatus) -> AgentStatus {
        let mut s = *status;
        if s.running {
            s.post_event_denied = !d.post;
            s.input_monitoring_denied = !d.listen;
        }
        s
    }

    // MARK: event-driven state

    fn changed(&mut self) {
        if let Some(f) = self.on_change.as_mut() {
            f();
        }
    }

    fn paused_on_disk(&self) -> bool {
        AgentStateFile::exists(&self.paths.data.join("agent-paused"))
    }

    /// Re-reads the published status. The file is writable by any process of the user, so a pid ≤ 0 or one that
    /// isn't alive (published, then crashed) never counts as running.
    pub fn read_status(&mut self) {
        let loaded = AgentStatus::load(&self.paths.agent_state());
        let mut s = loaded.unwrap_or_default();
        if s.running && (s.pid <= 0 || !is_alive(s.pid)) {
            s.running = false;
        }
        // Pause is persisted by the agent, so it is meaningful even while the agent isn't running.
        if !s.running && loaded.is_none_or(|l| l == AgentStatus::default()) {
            s.paused = self.paused_on_disk();
        }
        let was_running = self.status.running;
        self.status = s;
        if !s.running {
            self.details = None;
        } else {
            self.last_start = None;
        }
        if s.running && !was_running {
            if let Some(f) = self.on_became_running.as_mut() {
                f();
            }
        }
        self.status_events += 1;
        self.check_waiters();
        self.changed();
    }

    fn process_exited(&mut self, pid: i32) {
        if self.status.pid == pid && self.status.running {
            self.status.running = false;
            self.details = None;
            self.status_events += 1;
            self.check_waiters();
            self.changed();
        }
    }

    fn service_job(&mut self, job: impl FnOnce(&dyn AgentControl) -> Msg + Send + 'static) {
        self.outstanding += 1;
        let (control, tx, wake) = (self.control.clone(), self.tx.clone(), self.waker.clone());
        self.service.run(move || {
            let _ = tx.send(job(&*control));
            wake();
        });
    }

    /// Re-reads the unit's registration (systemctl show, on the service worker).
    pub fn refresh_registration(&mut self) {
        self.service_job(|c| Msg::Registration(c.registration()));
    }

    /// Asks systemd whether keyloom-inputd runs (onboarding).
    pub fn refresh_inputd(&mut self) {
        self.service_job(|c| Msg::Inputd(c.inputd_state()));
    }

    /// After a package upgrade: reloads a changed unit file and restarts a running agent onto it
    /// (`AgentService::reconcile`). Queued first at launch, so starts and stops clicked meanwhile act after it.
    pub fn reconcile_registration(&mut self) {
        if (self.is_test_isolated)() || (self.maintenance)() {
            return;
        }
        let pending = self.registrations.begin();
        self.service_job(move |c| {
            let _pending = pending;
            let error = c
                .reconcile()
                .err()
                .map(|e| format!("Background agent update failed: {e}"));
            Msg::Service {
                error,
                registration: c.registration(),
            }
        });
    }

    fn link_job(&mut self, job: impl FnOnce(&dyn AgentLink) -> Msg + Send + 'static) -> bool {
        // Checked per request: TestIsolation is latched, so removing the marker later doesn't re-enable it (TE-01).
        if (self.is_test_isolated)() {
            return false;
        }
        self.outstanding += 1;
        let (link, tx, wake) = (self.link.clone(), self.tx.clone(), self.waker.clone());
        self.ipc.run(move || {
            let _ = tx.send(job(&*link));
            wake();
        });
        true
    }

    /// Asks the running agent for its live details; a stopped agent is never contacted.
    pub fn refresh_details(&mut self) {
        if !self.status.running {
            self.details = None;
            return;
        }
        self.link_job(|l| Msg::Details(l.status()));
    }

    fn details_arrived(&mut self, r: Result<StatusReply, LinkError>) {
        match r {
            Ok(reply) if self.status.running => {
                let d = Details::from(reply);
                self.status = Self::applying(&d, &self.status);
                let old = d.agent_version != self.app_version && !d.agent_version.is_empty();
                self.details = Some(d);
                if old {
                    self.recover_from_version_mismatch();
                }
            }
            Ok(_) => {}
            Err(LinkError::ProtocolMismatch) => self.recover_from_version_mismatch(),
            Err(LinkError::Unavailable) => {}
        }
        self.changed();
    }

    /// After an update, an agent of the previous version can still be running (it speaks another protocol or reports
    /// another version): restart it, once per launch.
    fn recover_from_version_mismatch(&mut self) {
        if !self.status.running || self.restarted_for_mismatch {
            return;
        }
        self.restarted_for_mismatch = true;
        self.last_error = Some(VERSION_MISMATCH_MESSAGE.into());
        self.restart();
    }

    /// Re-reads registration, the published status and the agent's live details (the window becoming active again).
    pub fn recheck(&mut self) {
        self.refresh_registration();
        self.refresh_inputd();
        self.read_status();
        self.refresh_details();
    }

    /// "Check Again": restarts the agent if it can't type yet (bounded wait for its fresh status), then rechecks.
    pub fn check_again(&mut self, done: impl FnOnce(&mut AgentMonitor) + 'static) {
        if !Self::check_again_restarts(&self.status) {
            self.recheck();
            return done(self);
        }
        self.note_request(true);
        if self.refused_under_isolation() || self.refused_during_database_maintenance() {
            return done(self);
        }
        self.queue_restart();
        let deadline = Instant::now() + Self::START_TIMEOUT;
        self.add_waiter(
            deadline,
            WaitFor::Restart(Box::new(move |m: &mut AgentMonitor| {
                m.recheck();
                done(m);
            })),
        );
    }

    pub fn set_paused(&mut self, paused: bool) {
        if !self.can_control() {
            self.last_error = Some(if self.registration.installed {
                "Start the expansion agent to pause or resume it.".into()
            } else {
                "The background agent isn't installed. Reinstall Keyloom.".into()
            });
            return self.changed();
        }
        self.link_job(move |l| Msg::Paused(l.set_paused(paused)));
    }

    // MARK: commands

    fn note_request(&self, start: bool) {
        self.requests.count.fetch_add(1, Ordering::SeqCst);
        self.requests.last_was_start.store(start, Ordering::SeqCst);
    }

    /// In a test-isolated process the real agent unit and start at login are off limits: say so instead.
    fn refused_under_isolation(&mut self) -> bool {
        if !(self.is_test_isolated)() {
            return false;
        }
        self.last_error = Some(TestIsolationRefusal::MESSAGE.into());
        self.changed();
        true
    }

    fn refused_during_database_maintenance(&mut self) -> bool {
        if !(self.maintenance)() {
            return false;
        }
        self.last_error = Some(Self::DATABASE_MAINTENANCE_MESSAGE.into());
        self.changed();
        true
    }

    /// Manual start (verified by systemd, ≤ ~3 s on the worker). Doesn't turn on start at login.
    pub fn start(&mut self) {
        if !isolation::allows_agent_command("start", (self.is_test_isolated)()) {
            self.refused_under_isolation();
            return;
        }
        if self.refused_during_database_maintenance() {
            return;
        }
        self.note_request(true);
        self.launch(None);
    }

    /// One verified start on the service worker. A Stop clicked while it waited in the queue wins.
    fn launch(&mut self, done: Option<(u64, StartDone)>) {
        self.next_id += 1;
        let id = self.next_id;
        if let Some(done) = done {
            self.launches.insert(id, done);
        }
        let (requests, maintenance) = (self.requests.clone(), self.maintenance.clone());
        self.service_job(move |c| {
            let state = (requests.last_was_start.load(Ordering::SeqCst) && !maintenance())
                .then(|| c.start());
            Msg::Launched {
                id,
                state,
                registration: c.registration(),
            }
        });
    }

    fn launched(&mut self, id: u64, state: Option<AgentState>, registration: Registration) {
        self.registration = registration;
        let done = self.launches.remove(&id);
        let outcome = match &state {
            None => Some(StartOutcome::CouldNotStart(if (self.maintenance)() {
                Self::DATABASE_MAINTENANCE_MESSAGE.into()
            } else {
                "a stop was requested".into()
            })),
            Some(_) if self.registration.masked => Some(StartOutcome::Masked),
            Some(s) => Self::launch_outcome(s),
        };
        if let Some(s) = state {
            self.last_start = Some(s);
        }
        if let Some(StartOutcome::CouldNotStart(d)) = &outcome {
            if done.is_none() || d != "a stop was requested" {
                self.last_error = Some(format!("Could not start the agent: {d}"));
            }
        }
        self.read_status();
        match (done, outcome) {
            (Some((_, done)), Some(blocker)) => done(self, Some(blocker)),
            (Some((events, done)), None) => {
                // Started (or still starting): wait for the published status.
                let deadline = Instant::now() + Self::START_TIMEOUT;
                self.waiters.push(Waiter {
                    events,
                    deadline,
                    kind: WaitFor::Start(done),
                });
                self.arm_tick(deadline);
                self.check_waiters();
            }
            (None, _) => {}
        }
        self.changed();
    }

    /// Starts the agent and waits (bounded, woken by status events) until it is verified running. `done` gets None
    /// once it runs, otherwise why it isn't.
    pub fn start_and_wait(
        &mut self,
        done: impl FnOnce(&mut AgentMonitor, Option<StartOutcome>) + 'static,
    ) {
        if self.status.running {
            return done(self, None);
        }
        if !isolation::allows_agent_command("start", (self.is_test_isolated)()) {
            self.refused_under_isolation();
            return done(
                self,
                Some(StartOutcome::CouldNotStart(
                    "test isolation is active".into(),
                )),
            );
        }
        if self.refused_during_database_maintenance() {
            return done(
                self,
                Some(StartOutcome::CouldNotStart(
                    Self::DATABASE_MAINTENANCE_MESSAGE.into(),
                )),
            );
        }
        self.note_request(true);
        // Only a status published after this start counts: an older "inputd refused" may be stale.
        let events = self.status_events;
        self.launch(Some((events, Box::new(done))));
    }

    /// Onboarding's one click (`systemctl --user enable --now`): start at login on, then start and wait.
    pub fn turn_on(
        &mut self,
        done: impl FnOnce(&mut AgentMonitor, Option<StartOutcome>) + 'static,
    ) {
        self.set_start_at_login(true);
        self.start_and_wait(done);
    }

    pub fn stop(&mut self) {
        // The CLI may stop under isolation (teardown); the app never touches the production unit (macOS parity).
        if self.refused_under_isolation() {
            return;
        }
        self.note_request(false);
        self.service_job(|c| {
            c.stop();
            Msg::Service {
                error: None,
                registration: c.registration(),
            }
        });
    }

    pub fn restart(&mut self) {
        if !isolation::allows_agent_command("restart", (self.is_test_isolated)()) {
            self.refused_under_isolation();
            return;
        }
        if self.refused_during_database_maintenance() {
            return;
        }
        self.note_request(true); // now, so a Stop clicked while this waits in the queue wins
        self.queue_restart();
    }

    fn queue_restart(&mut self) {
        let (requests, maintenance) = (self.requests.clone(), self.maintenance.clone());
        self.service_job(move |c| {
            if requests.last_was_start.load(Ordering::SeqCst) && !maintenance() {
                c.restart();
            }
            Msg::Service {
                error: None,
                registration: c.registration(),
            }
        });
    }

    /// The user's choice; independent of starting or stopping the agent now (`systemctl enable` runs nothing).
    /// Queued changes each apply the latest choice when they run, so the last one applies the last click.
    pub fn set_start_at_login(&mut self, on: bool) {
        if !isolation::allows_login_start((self.is_test_isolated)()) {
            self.refused_under_isolation();
            return;
        }
        if self.refused_during_database_maintenance() {
            return;
        }
        *self
            .start_at_login_choice
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = on;
        let (choice, maintenance) = (self.start_at_login_choice.clone(), self.maintenance.clone());
        let pending = self.registrations.begin();
        self.service_job(move |c| {
            let _pending = pending;
            let error = if maintenance() {
                Some(Self::DATABASE_MAINTENANCE_MESSAGE.to_string())
            } else {
                let applied = *choice.lock().unwrap_or_else(|p| p.into_inner());
                c.set_start_at_login(applied)
                    .err()
                    .map(|e| format!("Start at login change failed: {e}"))
            };
            Msg::Service {
                error,
                registration: c.registration(),
            }
        });
    }

    // MARK: waits

    /// Blocks until the registration changes queued so far have finished: true at once when none is pending, false
    /// after `registration_wait_limit`. Never call it on the GTK main loop (data operations call it on a worker).
    /// shortcut: unlike the Swift async wait it can't be cancelled; the bounded limit is the only way out.
    pub fn wait_for_registration_changes(&self) -> bool {
        self.registrations.wait(self.registration_wait_limit)
    }

    /// `wait_for_registration_changes` for another thread (`DataOperationControl::live`), with the current limit.
    pub fn registration_waiter(&self) -> impl Fn() -> bool + Send + Sync + 'static {
        let (registrations, limit) = (self.registrations.clone(), self.registration_wait_limit);
        move || registrations.wait(limit)
    }

    /// Tests: a registration change that stays pending until the returned value is dropped.
    pub fn begin_registration_change_for_testing(&self) -> PendingRegistration {
        self.registrations.begin()
    }

    fn add_waiter(&mut self, deadline: Instant, kind: WaitFor) {
        let events = self.status_events;
        self.waiters.push(Waiter {
            events,
            deadline,
            kind,
        });
        self.arm_tick(deadline);
    }

    fn arm_tick(&mut self, deadline: Instant) {
        let (tx, wake) = (self.tx.clone(), self.waker.clone());
        std::thread::spawn(move || {
            std::thread::sleep(deadline.saturating_duration_since(Instant::now()));
            let _ = tx.send(Msg::Tick);
            wake();
        });
    }

    fn check_waiters(&mut self) {
        let now = Instant::now();
        let waiters = std::mem::take(&mut self.waiters);
        for w in waiters {
            let fresh = self.status_events != w.events;
            match w.kind {
                WaitFor::Start(done) => {
                    if self.status.running {
                        done(self, None);
                    } else if fresh && self.status.input_monitoring_denied {
                        done(self, Some(StartOutcome::InputdRefused));
                    } else if now >= w.deadline {
                        done(self, Some(StartOutcome::TimedOut));
                    } else {
                        self.waiters.push(Waiter {
                            kind: WaitFor::Start(done),
                            ..w
                        });
                    }
                }
                WaitFor::Restart(done) => {
                    if (fresh && self.status.running) || now >= w.deadline {
                        done(self);
                    } else {
                        self.waiters.push(Waiter {
                            kind: WaitFor::Restart(done),
                            ..w
                        });
                    }
                }
            }
        }
    }

    // MARK: pump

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
            Msg::StatusFileChanged => self.read_status(),
            Msg::ProcessExited(pid) => self.process_exited(pid),
            Msg::Tick => self.check_waiters(),
            Msg::Registration(r) => {
                self.outstanding -= 1;
                self.registration = r;
                self.changed();
            }
            Msg::Inputd(s) => {
                self.outstanding -= 1;
                self.inputd = Some(s);
                self.changed();
            }
            Msg::Launched {
                id,
                state,
                registration,
            } => {
                self.outstanding -= 1;
                self.launched(id, state, registration);
            }
            Msg::Service {
                error,
                registration,
            } => {
                self.outstanding -= 1;
                if error.is_some() {
                    self.last_error = error;
                }
                self.registration = registration;
                self.read_status();
            }
            Msg::Details(r) => {
                self.outstanding -= 1;
                self.details_arrived(r);
            }
            Msg::Paused(r) => {
                self.outstanding -= 1;
                match r {
                    Ok(p) => self.status.paused = p,
                    Err(LinkError::ProtocolMismatch) => self.recover_from_version_mismatch(),
                    Err(LinkError::Unavailable) => {}
                }
                self.changed();
            }
        }
    }

    /// Blocks until every queued systemctl and socket request answered and no start or restart is still waiting
    /// (tests; never on the GTK main loop). False on timeout.
    pub fn wait_until_idle(&mut self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        while self.outstanding > 0 || !self.waiters.is_empty() {
            match self
                .rx
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            {
                Ok(msg) => self.handle(msg),
                Err(_) => return false,
            }
        }
        self.pump();
        true
    }
}

/// kill(pid, 0): the process exists and is ours (the agent runs as this user).
fn is_alive(pid: i32) -> bool {
    rustix::process::Pid::from_raw(pid)
        .is_some_and(|p| rustix::process::test_kill_process(p).is_ok())
}

/// Linux: inotify on the runtime directory (the state file) and a pidfd on the published pid.
#[cfg(target_os = "linux")]
mod watch {
    use std::mem::MaybeUninit;
    use std::os::fd::{AsFd, OwnedFd};
    use std::os::unix::fs::DirBuilderExt;
    use std::sync::Arc;
    use std::sync::mpsc::Sender;

    use keyloom_core::{AgentStatus, Paths};
    use rustix::event::{EventfdFlags, PollFd, PollFlags};
    use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
    use rustix::process::{Pid, PidfdFlags, pidfd_open};

    use super::Msg;
    use crate::sync_coordinator::Waker;

    pub(super) struct Watcher {
        stop: Arc<OwnedFd>,
    }

    impl Watcher {
        pub(super) fn start(paths: &Paths, tx: Sender<Msg>, wake: Waker) -> Option<Self> {
            let _ = std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&paths.runtime);
            let ino = inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK).ok()?;
            let flags = WatchFlags::CLOSE_WRITE
                | WatchFlags::MODIFY
                | WatchFlags::CREATE
                | WatchFlags::DELETE
                | WatchFlags::MOVED_TO
                | WatchFlags::ONLYDIR;
            inotify::add_watch(&ino, &paths.runtime, flags).ok()?;
            let stop = Arc::new(
                rustix::event::eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK).ok()?,
            );
            let (stop_rx, state_file) = (stop.clone(), paths.agent_state());
            let name = state_file.file_name()?.to_os_string();
            std::thread::Builder::new()
                .name("keyloom-agent-watch".into())
                .spawn(move || {
                    let mut armed: Option<(i32, OwnedFd)> = None;
                    let mut exited: Option<i32> = None;
                    let mut buf = [MaybeUninit::<u8>::uninit(); 4096];
                    loop {
                        let want = AgentStatus::load(&state_file)
                            .filter(|s| s.running && s.pid > 0)
                            .map(|s| s.pid);
                        if want != armed.as_ref().map(|a| a.0) && want != exited {
                            armed = want.and_then(|p| {
                                Some((p, pidfd_open(Pid::from_raw(p)?, PidfdFlags::empty()).ok()?))
                            });
                        }
                        let mut fds = vec![
                            PollFd::new(&ino, PollFlags::IN),
                            PollFd::new(&*stop_rx, PollFlags::IN),
                        ];
                        if let Some((_, fd)) = &armed {
                            fds.push(PollFd::new(fd, PollFlags::IN));
                        }
                        match rustix::event::poll(&mut fds, None) {
                            Ok(_) | Err(rustix::io::Errno::INTR) => {}
                            Err(_) => return,
                        }
                        if !fds[1].revents().is_empty() {
                            return;
                        }
                        let pid_exited = fds.get(2).is_some_and(|f| !f.revents().is_empty());
                        let ino_ready = !fds[0].revents().is_empty();
                        drop(fds);
                        if pid_exited {
                            if let Some((pid, _)) = armed.take() {
                                exited = Some(pid);
                                let _ = tx.send(Msg::ProcessExited(pid));
                                wake();
                            }
                        }
                        if ino_ready {
                            let mut relevant = false;
                            let mut reader = inotify::Reader::new(ino.as_fd(), &mut buf);
                            while let Ok(event) = reader.next() {
                                relevant |= event
                                    .file_name()
                                    .is_some_and(|n| n.to_bytes() == name.as_encoded_bytes());
                            }
                            if relevant {
                                let _ = tx.send(Msg::StatusFileChanged);
                                wake();
                            }
                        }
                    }
                })
                .ok()?;
            Some(Watcher { stop })
        }
    }

    impl Drop for Watcher {
        fn drop(&mut self) {
            let _ = rustix::io::write(&*self.stop, &1u64.to_ne_bytes());
        }
    }
}

/// Other systems (native `cargo test` on a Mac): no live events; `read_status` and `recheck` still work.
#[cfg(not(target_os = "linux"))]
mod watch {
    use std::sync::mpsc::Sender;

    use keyloom_core::Paths;

    use super::Msg;
    use crate::sync_coordinator::Waker;

    pub(super) struct Watcher;

    impl Watcher {
        pub(super) fn start(_paths: &Paths, _tx: Sender<Msg>, _wake: Waker) -> Option<Self> {
            None
        }
    }
}
