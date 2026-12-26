//! Ports of AgentStateTests (app parts), IsolationSideEffectTests (agent parts), PermissionScreenTests (as onboarding
//! checks), PostEventAccessFlowTests (as applicable) and RegistrationOrderingTests for the Linux AgentMonitor. The
//! systemctl calls and the agent socket are fakes; status comes from a state file in a temp KEYLOOM_HOME.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use keyloom_appmodel::agent_monitor::{
    AgentControl, AgentLink, AgentMonitor, Capability, CheckState, Details, LinkError,
    OnboardingCheck, Registration, StartOutcome, TestIsolationRefusal,
};
use keyloom_core::{AgentStatus, Paths};
use keyloom_ipc::agent::StatusReply;
use keyloom_service::{AgentState, InputdState, ReconcileResult, VERSION_MISMATCH_MESSAGE};
use keyloom_storage::{Latch, TestIsolation};
use tempfile::TempDir;

const WAIT: Duration = Duration::from_secs(20);

struct ControlState {
    log: Vec<String>,
    start: AgentState,
    /// Published by `start` (as the agent would), before it returns.
    publish_on_start: Option<AgentStatus>,
    registration: Registration,
    reconcile: Result<ReconcileResult, String>,
    gate: Option<Receiver<()>>,
    entered: Option<Sender<()>>,
    login_error: Option<String>,
}

struct FakeControl {
    state: Mutex<ControlState>,
    paths: Paths,
}

impl FakeControl {
    fn new(paths: &Paths) -> Arc<Self> {
        Arc::new(FakeControl {
            state: Mutex::new(ControlState {
                log: Vec::new(),
                start: AgentState::Running { pid: Some(1) },
                publish_on_start: None,
                registration: Registration {
                    installed: true,
                    ..Registration::default()
                },
                reconcile: Ok(ReconcileResult::UpToDate),
                gate: None,
                entered: None,
                login_error: None,
            }),
            paths: paths.clone(),
        })
    }
    fn s(&self) -> std::sync::MutexGuard<'_, ControlState> {
        self.state.lock().unwrap()
    }
    fn log(&self) -> Vec<String> {
        self.s().log.clone()
    }
    fn add(&self, entry: String) {
        self.s().log.push(entry);
    }
}

impl AgentControl for FakeControl {
    fn start(&self) -> AgentState {
        self.add("start".into());
        let (state, publish) = {
            let s = self.s();
            (s.start.clone(), s.publish_on_start)
        };
        if let Some(status) = publish {
            publish_status(&self.paths, status);
        }
        state
    }
    fn stop(&self) {
        self.add("stop".into());
    }
    fn restart(&self) -> AgentState {
        self.add("restart".into());
        AgentState::Running { pid: Some(1) }
    }
    fn set_start_at_login(&self, on: bool) -> Result<(), String> {
        self.add(format!("login {on}"));
        self.s().login_error.clone().map_or(Ok(()), Err)
    }
    fn registration(&self) -> Registration {
        self.s().registration.clone()
    }
    fn reconcile(&self) -> Result<ReconcileResult, String> {
        let (gate, entered) = {
            let mut s = self.s();
            (s.gate.take(), s.entered.take())
        };
        if let Some(e) = entered {
            let _ = e.send(());
        }
        if let Some(g) = gate {
            let _ = g.recv();
        }
        self.add("reconcile".into());
        self.s().reconcile.clone()
    }
    fn inputd_state(&self) -> InputdState {
        InputdState::Active
    }
}

struct FakeLink {
    calls: AtomicUsize,
    reply: Mutex<Result<StatusReply, LinkError>>,
}

impl FakeLink {
    fn new() -> Arc<Self> {
        Arc::new(FakeLink {
            calls: AtomicUsize::new(0),
            reply: Mutex::new(Ok(reply(env!("CARGO_PKG_VERSION")))),
        })
    }
    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

impl AgentLink for FakeLink {
    fn status(&self) -> Result<StatusReply, LinkError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.reply.lock().unwrap().clone()
    }
    fn set_paused(&self, paused: bool) -> Result<bool, LinkError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(paused)
    }
}

fn reply(version: &str) -> StatusReply {
    StatusReply {
        snippet_count: 3,
        generation: 1,
        listen: true,
        post: true,
        paused: false,
        agent_version: version.into(),
        agent_status: AgentStatus::default(),
        layout: "de(nodeadkeys)".into(),
        layout_source: "gnome".into(),
        focus_backend: "wlroots".into(),
        paste_available: true,
    }
}

fn home() -> (TempDir, Paths) {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::from_env(|k| (k == "KEYLOOM_HOME").then(|| dir.path().to_path_buf()));
    std::fs::create_dir_all(&paths.runtime).unwrap();
    std::fs::create_dir_all(&paths.data).unwrap();
    (dir, paths)
}

fn publish_status(paths: &Paths, status: AgentStatus) {
    assert!(status.publish(&paths.agent_state()));
}

fn running() -> AgentStatus {
    AgentStatus {
        pid: std::process::id() as i32, // alive, ours
        running: true,
        ..AgentStatus::default()
    }
}

struct Setup {
    _dir: TempDir,
    paths: Paths,
    control: Arc<FakeControl>,
    link: Arc<FakeLink>,
    monitor: AgentMonitor,
}

fn setup(isolated: bool) -> Setup {
    let (dir, paths) = home();
    let control = FakeControl::new(&paths);
    let link = FakeLink::new();
    let monitor = AgentMonitor::new(paths.clone(), control.clone(), link.clone())
        .with_isolation(Arc::new(move || isolated));
    Setup {
        _dir: dir,
        paths,
        control,
        link,
        monitor,
    }
}

type Started = Rc<RefCell<Option<Option<StartOutcome>>>>;

fn start_and_wait(m: &mut AgentMonitor) -> Option<StartOutcome> {
    let slot: Started = Rc::new(RefCell::new(None));
    let s = slot.clone();
    m.start_and_wait(move |_, o| *s.borrow_mut() = Some(o));
    assert!(m.wait_until_idle(WAIT));
    slot.borrow_mut().take().expect("start finished")
}

// MARK: state model (AgentStateTests)

#[test]
fn app_state_keeps_a_refused_start_until_the_agent_runs() {
    let failed = AgentState::Terminated("killed at launch".into());
    let stopped = AgentStatus::default();
    assert_eq!(
        AgentMonitor::agent_state_for(&stopped, Some(&failed)),
        failed
    );
    assert_eq!(
        AgentMonitor::agent_state_for(&stopped, Some(&AgentState::Running { pid: Some(1) })),
        AgentState::Stopped
    );
    let up = AgentStatus {
        pid: 4,
        running: true,
        ..AgentStatus::default()
    };
    assert_eq!(
        AgentMonitor::agent_state_for(&up, Some(&failed)),
        AgentState::Running { pid: Some(4) }
    );
    let refused = AgentStatus {
        input_monitoring_denied: true,
        ..AgentStatus::default()
    };
    assert_eq!(
        AgentMonitor::agent_state_for(&refused, Some(&failed)),
        AgentState::PermissionDenied
    );
}

#[test]
fn start_outcomes_reach_the_start_flow() {
    assert_eq!(
        AgentMonitor::launch_outcome(&AgentState::Running { pid: Some(1) }),
        None
    );
    assert_eq!(AgentMonitor::launch_outcome(&AgentState::Starting), None); // keeps waiting for the published status
    assert_eq!(
        AgentMonitor::launch_outcome(&AgentState::PermissionDenied),
        Some(StartOutcome::InputdRefused)
    );
    assert_eq!(
        AgentMonitor::launch_outcome(&AgentState::Terminated("x".into())),
        Some(StartOutcome::CouldNotStart("x".into()))
    );
    assert_eq!(
        AgentMonitor::launch_outcome(&AgentState::StartupFailed("y".into())),
        Some(StartOutcome::CouldNotStart("y".into()))
    );
}

/// Messages name only buttons that exist ("Turn On", "Check Again").
#[test]
fn start_messages_name_real_buttons_and_the_next_action() {
    let all = [
        StartOutcome::InputdRefused,
        StartOutcome::Masked,
        StartOutcome::CouldNotStart("x".into()),
        StartOutcome::TimedOut,
    ];
    for o in &all {
        assert!(o.message().contains("Turn On"), "{o:?}");
        let short = o.short_message();
        assert!(!short.is_empty() && short.chars().count() < 80);
        for term in [
            "evdev",
            "uinput",
            "systemctl",
            "pidfd",
            "SO_PEERCRED",
            "inotify",
        ] {
            assert!(!short.contains(term), "{short}");
        }
    }
    assert!(
        StartOutcome::InputdRefused
            .message()
            .contains("keyloom-inputd")
    );
    assert!(StartOutcome::Masked.message().contains("unmask"));
    assert!(StartOutcome::TimedOut.message().contains("try again"));
}

#[test]
fn summary_lines_and_tray_icons() {
    let s = |f: fn(&mut AgentStatus)| {
        let mut st = running();
        f(&mut st);
        AgentMonitor::summary_for(&st)
    };
    assert_eq!(s(|_| {}), "Expansion active");
    assert_eq!(s(|x| x.paused = true), "Expansion paused");
    assert_eq!(
        s(|x| x.post_event_denied = true),
        "Detecting shortcuts; typing isn't available yet"
    );
    assert_eq!(s(|x| x.running = false), "Expansion agent not running");
    assert!(s(|x| x.input_monitoring_denied = true).contains("keyboard service"));
    assert_eq!(
        s(|x| x.crash_loop = true),
        "Expansion stopped after repeated crashes"
    );
    let mut t = setup(false);
    assert_eq!(t.monitor.tray_icon_name(), "dialog-warning-symbolic");
    publish_status(&t.paths, running());
    t.monitor.read_status();
    assert_eq!(t.monitor.tray_icon_name(), "input-keyboard-symbolic");
}

// MARK: published status

#[test]
fn published_status_counts_only_a_live_pid() {
    let mut t = setup(false);
    let became = Rc::new(RefCell::new(0));
    let b = became.clone();
    t.monitor
        .set_on_became_running(move || *b.borrow_mut() += 1);
    publish_status(&t.paths, running());
    t.monitor.read_status();
    assert!(t.monitor.is_running() && *became.borrow() == 1);
    t.monitor.read_status();
    assert_eq!(*became.borrow(), 1); // only on the transition
    for pid in [0, -1, i32::MAX] {
        publish_status(
            &t.paths,
            AgentStatus {
                pid,
                running: true,
                ..AgentStatus::default()
            },
        );
        t.monitor.read_status();
        assert!(!t.monitor.is_running(), "pid {pid}");
    }
}

#[test]
fn pause_is_read_from_disk_while_the_agent_hasnt_published() {
    let mut t = setup(false);
    t.monitor.read_status();
    assert!(!t.monitor.is_paused());
    std::fs::write(t.paths.data.join("agent-paused"), b"").unwrap();
    t.monitor.read_status();
    assert!(t.monitor.is_paused());
}

// MARK: isolation (IsolationSideEffectTests)

#[test]
fn agent_lifecycle_is_refused_under_isolation() {
    let mut t = setup(true);
    let actions: [fn(&mut AgentMonitor); 5] = [
        |m| m.start(),
        |m| m.stop(),
        |m| m.restart(),
        |m| m.set_start_at_login(true),
        |m| m.set_start_at_login(false),
    ];
    for action in actions {
        t.monitor.last_error = None;
        action(&mut t.monitor);
        assert_eq!(
            t.monitor.last_error.as_deref(),
            Some(TestIsolationRefusal::MESSAGE)
        );
    }
    assert_eq!(
        start_and_wait(&mut t.monitor),
        Some(StartOutcome::CouldNotStart(
            "test isolation is active".into()
        ))
    );
    t.monitor.reconcile_registration();
    assert!(t.monitor.wait_until_idle(WAIT));
    assert!(t.control.log().is_empty());
}

#[test]
fn isolated_app_never_contacts_the_agent() {
    let mut t = setup(true);
    publish_status(&t.paths, running()); // a running (test) agent was published
    t.monitor.read_status();
    for _ in 0..3 {
        t.monitor.refresh_details();
    }
    t.monitor.set_paused(true);
    assert!(t.monitor.wait_until_idle(WAIT));
    assert_eq!(t.link.calls(), 0);
    assert!(t.monitor.details().is_none());
    assert!(t.monitor.is_running()); // the published test agent still shows as running
}

#[test]
fn non_isolated_app_asks_the_running_agent_and_never_a_stopped_one() {
    let mut t = setup(false);
    t.monitor.refresh_details(); // stopped: never contacted
    assert!(t.monitor.wait_until_idle(WAIT));
    assert_eq!(t.link.calls(), 0);
    publish_status(&t.paths, running());
    t.monitor.read_status();
    t.monitor.refresh_details();
    assert!(t.monitor.wait_until_idle(WAIT));
    assert_eq!(t.link.calls(), 1);
    let d = t.monitor.details().unwrap();
    assert_eq!(
        (d.layout.as_str(), d.focus_backend.as_str(), d.snippet_count),
        ("de(nodeadkeys)", "wlroots", 3)
    );
}

#[test]
fn removing_the_marker_keeps_the_app_isolated() {
    let support = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let db = elsewhere.path().join("keyloom.db");
    std::fs::write(&db, b"").unwrap();
    let marker = TestIsolation::marker_path(support.path());
    std::fs::write(&marker, format!("{}\n", db.display())).unwrap();
    let latch = Arc::new(Latch::new());
    let (s, l) = (support.path().to_path_buf(), latch.clone());
    let isolated = Arc::new(move || TestIsolation::is_active_in(&s, &|_| None, &l));
    assert!(isolated()); // app launch binds the latch
    assert!(latch.is_bound());

    let (_dir, paths) = home();
    let link = FakeLink::new();
    let mut m = AgentMonitor::new(paths.clone(), FakeControl::new(&paths), link.clone())
        .with_isolation(isolated.clone());
    publish_status(&paths, running());
    m.read_status();
    m.refresh_details();
    std::fs::remove_file(&marker).unwrap(); // teardown
    m.refresh_details();
    assert!(m.wait_until_idle(WAIT));
    assert_eq!(link.calls(), 0);
    assert!(isolated());
}

// MARK: onboarding (PermissionScreenTests)

fn status(running_: bool, refused: bool, no_typing: bool) -> AgentStatus {
    AgentStatus {
        pid: if running_ { 7 } else { 0 },
        running: running_,
        input_monitoring_denied: refused,
        post_event_denied: no_typing,
        ..AgentStatus::default()
    }
}

#[test]
fn verified_only_from_a_running_agent() {
    let stopped = status(false, false, false);
    let refused = status(false, true, false);
    let no_typing = status(true, false, true);
    let allowed = status(true, false, false);
    assert!(!AgentMonitor::is_verified(Capability::Shortcuts, &stopped));
    assert!(!AgentMonitor::is_verified(Capability::Typing, &stopped));
    assert!(!AgentMonitor::is_verified(Capability::Shortcuts, &refused));
    assert!(AgentMonitor::is_verified(Capability::Shortcuts, &no_typing));
    assert!(!AgentMonitor::is_verified(Capability::Typing, &no_typing));
    assert!(AgentMonitor::is_verified(Capability::Typing, &allowed));
    // A stale "not denied" bit on a stopped agent is not a capability.
    assert!(!AgentMonitor::is_verified(
        Capability::Typing,
        &AgentStatus {
            pid: 7,
            ..AgentStatus::default()
        }
    ));
}

#[test]
fn get_started_needs_inputd_and_both_capabilities() {
    let active = Some(&InputdState::Active);
    assert!(!AgentMonitor::get_started_enabled(
        active,
        &status(false, false, false)
    ));
    assert!(!AgentMonitor::get_started_enabled(
        active,
        &status(false, true, false)
    ));
    assert!(!AgentMonitor::get_started_enabled(
        active,
        &status(true, false, true)
    ));
    assert!(AgentMonitor::get_started_enabled(
        active,
        &status(true, false, false)
    ));
    assert!(!AgentMonitor::get_started_enabled(
        None,
        &status(true, false, false)
    ));
    let inactive = InputdState::Inactive("inactive".into());
    assert!(!AgentMonitor::get_started_enabled(
        Some(&inactive),
        &status(true, false, false)
    ));
}

#[test]
fn turn_on_is_disabled_in_flight_and_once_verified() {
    assert!(AgentMonitor::turn_on_enabled(
        &status(false, false, false),
        false
    ));
    assert!(!AgentMonitor::turn_on_enabled(
        &status(false, false, false),
        true
    ));
    assert!(!AgentMonitor::turn_on_enabled(
        &status(true, false, false),
        false
    ));
    assert!(AgentMonitor::turn_on_enabled(
        &status(true, false, true),
        false
    ));
}

#[test]
fn fresh_checks_only_while_pending_and_bounded() {
    let no_typing = status(true, false, true);
    let refused = status(false, true, false);
    let typing: HashSet<Capability> = [Capability::Typing].into();
    let shortcuts: HashSet<Capability> = [Capability::Shortcuts].into();
    assert!(AgentMonitor::needs_fresh_check(&typing, &no_typing));
    assert!(!AgentMonitor::needs_fresh_check(
        &HashSet::new(),
        &no_typing
    ));
    assert!(!AgentMonitor::needs_fresh_check(&shortcuts, &no_typing)); // already verified
    assert!(AgentMonitor::needs_fresh_check(&shortcuts, &refused));
    assert!(AgentMonitor::continue_checking(
        Duration::ZERO,
        &typing,
        &no_typing
    ));
    assert!(AgentMonitor::continue_checking(
        Duration::from_secs(55),
        &typing,
        &no_typing
    ));
    assert!(!AgentMonitor::continue_checking(
        Duration::from_secs(60),
        &typing,
        &no_typing
    ));
    assert!(!AgentMonitor::continue_checking(
        Duration::from_secs(5),
        &typing,
        &status(true, false, false)
    ));
    assert_eq!(
        (AgentMonitor::CHECK_INTERVAL, AgentMonitor::CHECK_LIMIT),
        (Duration::from_secs(5), Duration::from_secs(60))
    );
}

fn details(layout_source: &str, focus: &str) -> Details {
    Details::from(StatusReply {
        layout: "us".into(),
        layout_source: layout_source.into(),
        focus_backend: focus.into(),
        ..reply("x")
    })
}

#[test]
fn onboarding_rows_replace_the_permission_rows() {
    let rows = AgentMonitor::onboarding_rows_for(None, &status(false, false, false), None);
    let checks: Vec<OnboardingCheck> = rows.iter().map(|r| r.check).collect();
    assert_eq!(
        checks,
        [
            OnboardingCheck::InputDaemon,
            OnboardingCheck::Agent,
            OnboardingCheck::Layout,
            OnboardingCheck::FocusDetection
        ]
    );
    assert_eq!(rows[0].state, CheckState::Checking);
    assert_eq!(rows[1].state, CheckState::Problem);
    assert!(rows[1].detail.contains("Turn On"));
    assert_eq!(
        (rows[2].state, rows[3].state),
        (CheckState::Checking, CheckState::Checking)
    );

    let inactive = InputdState::Inactive("failed".into());
    let rows =
        AgentMonitor::onboarding_rows_for(Some(&inactive), &status(false, true, false), None);
    assert_eq!(rows[0].state, CheckState::Problem);
    assert!(
        rows[0]
            .detail
            .contains("sudo systemctl enable --now keyloom-inputd")
            && rows[0].detail.contains("failed")
    );
    assert!(rows[1].detail.contains("keyboard service"));

    let up = status(true, false, false);
    let d = details("gnome", "wlroots");
    let rows = AgentMonitor::onboarding_rows_for(Some(&InputdState::Active), &up, Some(&d));
    assert!(rows.iter().all(|r| r.state == CheckState::Ok), "{rows:?}");
    assert!(rows[2].detail.contains("us") && rows[2].detail.contains("gnome"));

    // GNOME on Wayland: no focus backend, a warning (not a blocker); no detected layout: a warning too.
    let d = details("default", "unknown");
    let rows = AgentMonitor::onboarding_rows_for(Some(&InputdState::Active), &up, Some(&d));
    assert_eq!(
        (rows[2].state, rows[3].state),
        (CheckState::Warning, CheckState::Warning)
    );
    assert_eq!(rows[3].detail, AgentMonitor::GNOME_WAYLAND_NOTE);
    assert!(AgentMonitor::get_started_enabled(
        Some(&InputdState::Active),
        &up
    ));

    let rows = AgentMonitor::onboarding_rows_for(
        Some(&InputdState::Unknown("timed out".into())),
        &status(true, false, true),
        None,
    );
    assert_eq!(
        (rows[0].state, rows[1].state),
        (CheckState::Warning, CheckState::Problem)
    );
    assert!(rows[1].detail.contains("Check Again"));
}

#[test]
fn visible_notes_avoid_technical_terms() {
    let texts = [
        AgentMonitor::limited_mode_note(Some(false)).unwrap(),
        AgentMonitor::limited_mode_note(None).unwrap(),
        AgentMonitor::GNOME_WAYLAND_NOTE,
    ];
    for text in texts {
        for term in ["evdev", "uinput", "pidfd", "inotify", "xkb", "zwlr"] {
            assert!(!text.contains(term), "{text}");
        }
    }
}

// MARK: typing (PostEventAccessFlowTests, as applicable)

#[test]
fn limited_mode_unless_typing_is_available() {
    assert_eq!(AgentMonitor::limited_mode_note(Some(true)), None);
    assert!(
        AgentMonitor::limited_mode_note(Some(false))
            .unwrap()
            .contains("snippets aren't inserted")
    );
    assert!(AgentMonitor::limited_mode_note(None).is_some());
}

#[test]
fn a_stopped_agent_has_unknown_typing() {
    assert_eq!(setup(false).monitor.typing_available(), None);
}

#[test]
fn live_agent_details_override_the_stale_published_typing_state() {
    let post = |p: bool| {
        Details::from(StatusReply {
            post: p,
            ..reply("x")
        })
    };
    let stale = AgentStatus {
        pid: 42,
        running: true,
        post_event_denied: true,
        ..AgentStatus::default()
    };
    assert!(!AgentMonitor::applying(&post(true), &stale).post_event_denied);
    let fine = AgentStatus {
        pid: 42,
        running: true,
        ..AgentStatus::default()
    };
    assert!(AgentMonitor::applying(&post(false), &fine).post_event_denied);
    let stopped = AgentStatus {
        post_event_denied: true,
        ..AgentStatus::default()
    };
    assert_eq!(AgentMonitor::applying(&post(true), &stopped), stopped);
}

#[test]
fn check_again_restarts_only_a_running_agent_that_cant_type() {
    assert!(AgentMonitor::check_again_restarts(&status(
        true, false, true
    )));
    assert!(!AgentMonitor::check_again_restarts(&status(
        true, false, false
    )));
    assert!(!AgentMonitor::check_again_restarts(&status(
        false, false, true
    )));
}

// MARK: start flow

#[test]
fn start_and_wait_returns_once_the_agent_runs() {
    let mut t = setup(false);
    t.control.s().publish_on_start = Some(running());
    assert_eq!(start_and_wait(&mut t.monitor), None);
    assert!(t.monitor.is_running() && t.monitor.last_start().is_none());
    assert_eq!(t.control.log(), ["start"]);
    assert_eq!(start_and_wait(&mut t.monitor), None); // already running: no second start
    assert_eq!(t.control.log(), ["start"]);
}

#[test]
fn start_and_wait_reports_why_it_didnt_run() {
    let mut t = setup(false);
    t.control.s().start = AgentState::PermissionDenied;
    assert_eq!(
        start_and_wait(&mut t.monitor),
        Some(StartOutcome::InputdRefused)
    );
    assert_eq!(t.monitor.agent_state(), AgentState::PermissionDenied);

    t.control.s().start = AgentState::StartupFailed("exited with code 1".into());
    assert_eq!(
        start_and_wait(&mut t.monitor),
        Some(StartOutcome::CouldNotStart("exited with code 1".into()))
    );
    assert_eq!(
        t.monitor.last_error.as_deref(),
        Some("Could not start the agent: exited with code 1")
    );

    // Still starting, then the agent publishes that inputd refused it.
    t.control.s().start = AgentState::Starting;
    t.control.s().publish_on_start = Some(AgentStatus {
        input_monitoring_denied: true,
        ..AgentStatus::default()
    });
    assert_eq!(
        start_and_wait(&mut t.monitor),
        Some(StartOutcome::InputdRefused)
    );

    let mut t = setup(false);
    t.control.s().registration.masked = true;
    assert_eq!(start_and_wait(&mut t.monitor), Some(StartOutcome::Masked));
}

#[test]
fn turn_on_enables_start_at_login_then_starts() {
    let mut t = setup(false);
    t.control.s().publish_on_start = Some(running());
    let slot: Started = Rc::new(RefCell::new(None));
    let s = slot.clone();
    t.monitor.turn_on(move |_, o| *s.borrow_mut() = Some(o));
    assert!(t.monitor.wait_until_idle(WAIT));
    assert_eq!(slot.borrow_mut().take(), Some(None));
    assert_eq!(t.control.log(), ["login true", "start"]);
}

#[test]
fn database_maintenance_refuses_agent_changes() {
    let mut t = setup(false);
    t.monitor.set_database_maintenance_check(Arc::new(|| true));
    t.monitor.start();
    assert_eq!(
        t.monitor.last_error.as_deref(),
        Some(AgentMonitor::DATABASE_MAINTENANCE_MESSAGE)
    );
    t.monitor.restart();
    t.monitor.set_start_at_login(true);
    assert_eq!(
        start_and_wait(&mut t.monitor),
        Some(StartOutcome::CouldNotStart(
            AgentMonitor::DATABASE_MAINTENANCE_MESSAGE.into()
        ))
    );
    t.monitor.reconcile_registration();
    assert!(t.monitor.wait_until_idle(WAIT));
    assert!(t.control.log().is_empty());
}

#[test]
fn an_agent_from_an_older_version_is_restarted_once() {
    let mut t = setup(false);
    publish_status(&t.paths, running());
    t.monitor.read_status();
    *t.link.reply.lock().unwrap() = Ok(reply("0.0.1"));
    t.monitor.refresh_details();
    assert!(t.monitor.wait_until_idle(WAIT));
    assert_eq!(
        t.monitor.last_error.as_deref(),
        Some(VERSION_MISMATCH_MESSAGE)
    );
    assert_eq!(t.control.log(), ["restart"]);
    *t.link.reply.lock().unwrap() = Err(LinkError::ProtocolMismatch);
    t.monitor.refresh_details();
    assert!(t.monitor.wait_until_idle(WAIT));
    assert_eq!(t.control.log(), ["restart"]); // once per launch

    let mut t = setup(false);
    publish_status(&t.paths, running());
    t.monitor.read_status();
    *t.link.reply.lock().unwrap() = Err(LinkError::ProtocolMismatch);
    t.monitor.refresh_details();
    assert!(t.monitor.wait_until_idle(WAIT));
    assert_eq!(t.control.log(), ["restart"]);
}

#[test]
fn pause_needs_a_running_installed_agent() {
    let mut t = setup(false);
    t.monitor.set_paused(true);
    assert!(
        t.monitor
            .last_error
            .as_deref()
            .unwrap()
            .contains("isn't installed")
    );
    t.monitor.refresh_registration();
    assert!(t.monitor.wait_until_idle(WAIT));
    t.monitor.set_paused(true);
    assert!(
        t.monitor
            .last_error
            .as_deref()
            .unwrap()
            .contains("Start the expansion agent")
    );
    publish_status(&t.paths, running());
    t.monitor.read_status();
    t.monitor.set_paused(true);
    assert!(t.monitor.wait_until_idle(WAIT));
    assert!(t.monitor.is_paused() && t.link.calls() == 1);
}

#[test]
fn service_errors_are_reported() {
    let mut t = setup(false);
    t.control.s().reconcile = Err("daemon-reload failed".into());
    t.monitor.reconcile_registration();
    assert!(t.monitor.wait_until_idle(WAIT));
    assert_eq!(
        t.monitor.last_error.as_deref(),
        Some("Background agent update failed: daemon-reload failed")
    );
    t.control.s().login_error = Some("Access denied".into());
    t.monitor.set_start_at_login(true);
    assert!(t.monitor.wait_until_idle(WAIT));
    assert_eq!(
        t.monitor.last_error.as_deref(),
        Some("Start at login change failed: Access denied")
    );
}

#[test]
fn inputd_state_feeds_the_onboarding_rows() {
    let mut t = setup(false);
    assert!(t.monitor.inputd().is_none());
    t.monitor.recheck();
    assert!(t.monitor.wait_until_idle(WAIT));
    assert_eq!(t.monitor.inputd(), Some(&InputdState::Active));
    assert_eq!(t.monitor.onboarding_rows()[0].state, CheckState::Ok);
}

// MARK: ordering (RegistrationOrderingTests): the serial service worker keeps the UI's order

/// Blocks the next reconcile until the returned sender is used; returns once the reconcile started.
fn block_reconcile(t: &mut Setup) -> Sender<()> {
    let (gate_tx, gate_rx) = mpsc::channel();
    let (entered_tx, entered_rx) = mpsc::channel();
    {
        let mut s = t.control.s();
        s.gate = Some(gate_rx);
        s.entered = Some(entered_tx);
        s.reconcile = Ok(ReconcileResult::Restarted);
    }
    t.monitor.reconcile_registration();
    entered_rx.recv_timeout(WAIT).unwrap(); // deterministic: no sleep-based guess that it started
    gate_tx
}

#[test]
fn start_during_reconcile_runs_after_it_and_is_not_undone() {
    let mut t = setup(false);
    let gate = block_reconcile(&mut t);
    t.monitor.start();
    std::thread::sleep(Duration::from_millis(100));
    assert!(t.control.log().is_empty()); // the start waits for the reconcile
    gate.send(()).unwrap();
    assert!(t.monitor.wait_until_idle(WAIT));
    assert_eq!(t.control.log(), ["reconcile", "start"]);
}

#[test]
fn stop_during_reconcile_is_not_undone() {
    let mut t = setup(false);
    let gate = block_reconcile(&mut t);
    t.monitor.stop();
    gate.send(()).unwrap();
    assert!(t.monitor.wait_until_idle(WAIT));
    assert_eq!(t.control.log(), ["reconcile", "stop"]);
}

#[test]
fn stop_clicked_after_a_waiting_start_or_restart_wins() {
    let mut t = setup(false);
    let gate = block_reconcile(&mut t);
    t.monitor.restart();
    t.monitor.start();
    t.monitor.stop();
    gate.send(()).unwrap();
    assert!(t.monitor.wait_until_idle(WAIT));
    assert_eq!(t.control.log(), ["reconcile", "stop"]);
}

#[test]
fn queued_start_at_login_changes_end_in_the_last_choice() {
    let mut t = setup(false);
    let gate = block_reconcile(&mut t);
    let clicks = [true, false, true, false, true, false];
    for on in clicks {
        t.monitor.set_start_at_login(on);
    }
    std::thread::sleep(Duration::from_millis(100));
    assert!(t.control.log().is_empty());
    gate.send(()).unwrap();
    assert!(t.monitor.wait_until_idle(WAIT));
    let log = t.control.log();
    assert_eq!(log.len(), clicks.len() + 1);
    assert_eq!(
        log.last().unwrap(),
        &format!("login {}", clicks.last().unwrap())
    );
}

#[test]
fn start_at_login_change_waits_for_a_pending_reconcile() {
    let mut t = setup(false);
    let gate = block_reconcile(&mut t);
    t.monitor.set_start_at_login(false);
    std::thread::sleep(Duration::from_millis(100));
    assert!(t.control.log().is_empty());
    gate.send(()).unwrap();
    assert!(t.monitor.wait_until_idle(WAIT));
    assert_eq!(t.control.log(), ["reconcile", "login false"]);
}

// MARK: registration waiters (MaintenanceLifecycleTests.everyRegistrationWaiterResumesOnceWithTheRightOutcome)

#[test]
fn every_registration_waiter_resumes_once_with_the_right_outcome() {
    let mut t = setup(false);
    assert!(t.monitor.wait_for_registration_changes()); // nothing pending

    let finish = t.monitor.begin_registration_change_for_testing();
    let (tx, rx) = mpsc::channel();
    for _ in 0..3 {
        let (wait, tx) = (t.monitor.registration_waiter(), tx.clone());
        std::thread::spawn(move || tx.send(wait()).unwrap());
    }
    // Still waiting while the change is pending. (No cancellation case: the blocking Rust wait can't be cancelled.)
    assert!(rx.recv_timeout(Duration::from_millis(100)).is_err());
    drop(finish);
    for _ in 0..3 {
        assert!(rx.recv_timeout(WAIT).unwrap());
    }
    assert!(rx.recv_timeout(Duration::from_millis(50)).is_err()); // each exactly once

    t.monitor.registration_wait_limit = Duration::from_millis(50);
    let stuck = t.monitor.begin_registration_change_for_testing();
    assert!(!t.monitor.wait_for_registration_changes()); // bounded
    assert!(!t.monitor.registration_waiter()());
    drop(stuck);
    assert!(t.monitor.wait_for_registration_changes());
}

#[test]
fn queued_reconcile_and_start_at_login_changes_hold_the_registration_barrier() {
    let mut t = setup(false);
    t.monitor.registration_wait_limit = Duration::from_millis(50);
    let gate = block_reconcile(&mut t);
    t.monitor.set_start_at_login(true);
    let wait = t.monitor.registration_waiter();
    assert!(!wait()); // a data operation would abort now
    gate.send(()).unwrap();
    t.monitor.registration_wait_limit = WAIT;
    assert!(t.monitor.wait_for_registration_changes());
    assert_eq!(t.control.log(), ["reconcile", "login true"]);
    assert!(t.monitor.wait_until_idle(WAIT));
}
