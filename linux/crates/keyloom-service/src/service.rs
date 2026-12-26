//! systemd control of the agent (`keyloom-agent.service`, a `systemd --user` unit) and the onboarding check of
//! `keyloom-inputd`. Port of `AgentService.swift`; used by the app and the CLI, never by the agent itself.
//!
//! Differences from macOS (launchd/SMAppService): the package installs the unit and each user enables it
//! (`systemctl --user enable`), so there is no registration or code-identity record. What an app update can leave behind is a unit file systemd hasn't reloaded
//! (`NeedDaemonReload`) or an agent from the previous version still running; `reconcile` and
//! `recover_version_mismatch` handle those.

use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use keyloom_core::{AgentStateFile, Paths};

use crate::autostart::Autostart;
use crate::runner::{CommandOutput, CommandRunner, SystemRunner};
use crate::state::{AgentState, CRASH_LOOP};
use crate::unit::{self, PROPERTIES, UnitState};

pub const AGENT_UNIT: &str = "keyloom-agent.service";
pub const INPUTD_UNIT: &str = "keyloom-inputd.service";
/// Shown by the app after `recover_version_mismatch` restarted the agent.
pub const VERSION_MISMATCH_MESSAGE: &str =
    "Restarted the expansion agent: it was from an older version of Keyloom.";

const SYSTEMCTL_TIMEOUT: Duration = Duration::from_secs(5);
const START_WINDOW: Duration = Duration::from_secs(3);
const LOCK_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentServiceError {
    pub message: String,
}

impl AgentServiceError {
    fn new(message: impl Into<String>) -> Self {
        AgentServiceError {
            message: message.into(),
        }
    }
}

impl fmt::Display for AgentServiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for AgentServiceError {}

/// What `reconcile` did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReconcileResult {
    UpToDate,
    /// The unit isn't installed (no package, or a tarball install without the user unit): left alone.
    NotRegistered,
    /// The user masked the unit: left alone, only reported (macOS: `requiresApproval`, turned off in Login Items).
    Masked,
    /// The unit file was reloaded and the running agent restarted onto it, verified running (macOS: `reregistered`).
    Restarted,
}

/// Whether keyloom-inputd (the system service that reads keyboards and types) is running, for onboarding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputdState {
    Active,
    /// `systemctl is-active` answered with this state (`inactive`, `failed`, `activating`, …).
    Inactive(String),
    /// systemctl failed or timed out.
    Unknown(String),
}

impl fmt::Display for InputdState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            InputdState::Active => f.write_str("keyloom-inputd is running"),
            InputdState::Inactive(s) => write!(
                f,
                "keyloom-inputd is not running ({s}); run `sudo systemctl enable --now keyloom-inputd`"
            ),
            InputdState::Unknown(d) => write!(f, "could not check keyloom-inputd: {d}"),
        }
    }
}

pub struct AgentService<R: CommandRunner = SystemRunner> {
    runner: R,
    paths: Paths,
}

impl AgentService<SystemRunner> {
    /// The real `systemctl`, paths from the environment.
    pub fn system() -> Self {
        AgentService::new(SystemRunner, Paths::resolve())
    }
}

impl<R: CommandRunner> AgentService<R> {
    pub fn new(runner: R, paths: Paths) -> Self {
        AgentService { runner, paths }
    }

    fn systemctl(&self, args: &[&str]) -> CommandOutput {
        let mut all = vec!["--user"];
        all.extend_from_slice(args);
        self.runner.run("systemctl", &all, SYSTEMCTL_TIMEOUT)
    }

    fn show(&self) -> CommandOutput {
        self.systemctl(&["show", PROPERTIES, AGENT_UNIT])
    }

    /// One `systemctl --user show` of the agent unit.
    pub fn unit(&self) -> Result<UnitState, AgentServiceError> {
        let r = self.show();
        if !r.succeeded() {
            return Err(AgentServiceError::new(format!(
                "Could not read the agent's systemd state: {}",
                r.output.trim()
            )));
        }
        Ok(UnitState::parse(&r.output))
    }

    pub fn is_installed(&self) -> bool {
        self.unit().is_ok_and(|u| u.is_installed())
    }

    pub fn is_running(&self) -> bool {
        self.unit().is_ok_and(|u| u.running())
    }

    // MARK: start at login

    /// The user's "start expansion at login" choice: the unit is enabled (per user, or for everyone by the package).
    pub fn starts_at_login(&self) -> bool {
        self.unit().is_ok_and(|u| u.is_enabled())
    }

    /// The login state for Settings.
    pub fn describe_login(&self) -> String {
        self.unit()
            .map_or_else(|e| e.message, |u| unit::describe(&u))
    }

    /// Enables or disables the unit at login. Doesn't start or stop the agent now (unlike the macOS login starter,
    /// `systemctl enable` runs nothing, so no `verifyLoginStart` is needed).
    pub fn set_start_at_login(&self, on: bool) -> Result<(), AgentServiceError> {
        if self.starts_at_login() == on {
            return Ok(());
        }
        let r = self.systemctl(&[if on { "enable" } else { "disable" }, AGENT_UNIT]);
        if !r.succeeded() {
            return Err(AgentServiceError::new(format!(
                "Could not turn {} start at login: {}",
                if on { "on" } else { "off" },
                r.output.trim()
            )));
        }
        if !on && self.starts_at_login() {
            // `systemctl --user disable` can't undo `systemctl --global enable`.
            return Err(AgentServiceError::new(
                "An administrator has turned on the agent at login for every user; they can turn that off \
                 with `sudo systemctl --global disable keyloom-agent`.",
            ));
        }
        Ok(())
    }

    // MARK: state, start, stop

    /// The agent unit's state according to systemd (one `show`, blocking ≤ 5 s), plus the crash-loop marker and a
    /// pending unit reload.
    pub fn state(&self) -> AgentState {
        state_from(&self.show(), self.stopped_after_crash_loop())
    }

    /// Starts the agent if it isn't running and reports what the start produced, not just that systemctl accepted
    /// it: blocking, at most ~3 s plus the systemctl timeouts. Clears the crash-loop history first, and reloads a
    /// changed unit file.
    pub fn start(&self) -> AgentState {
        self.clear_crash_loop();
        match self.unit() {
            Ok(u) if !u.is_installed() => {
                return AgentState::StartupFailed(format!(
                    "{AGENT_UNIT} is not installed; reinstall Keyloom"
                ));
            }
            Ok(u) if u.need_daemon_reload => {
                let _ = self.systemctl(&["daemon-reload"]);
            }
            _ => {}
        }
        self.verified_start(false, START_WINDOW)
    }

    /// Restarts the agent; verified like `start`.
    pub fn restart(&self) -> AgentState {
        self.clear_crash_loop();
        self.verified_start(true, START_WINDOW)
    }

    /// Graceful stop (SIGTERM → clean exit). `Restart=on-failure` doesn't restart it, so it stays stopped until it
    /// is started again (or the next login, if it starts at login).
    pub fn stop(&self) -> CommandOutput {
        self.systemctl(&["stop", AGENT_UNIT])
    }

    pub(crate) fn verified_start(&self, restart: bool, window: Duration) -> AgentState {
        if !restart {
            let now = UnitState::parse(&self.show().output);
            if now.running() {
                return now.classify(); // `start` would be a no-op
            }
        }
        let verb = if restart { "restart" } else { "start" };
        let Some(o) = self.observe(verb, window) else {
            // A systemctl call hit its timeout. Read the unit once more and report what it shows (e.g. exit 77).
            let after = self.show();
            if !after.timed_out() {
                let u = UnitState::parse(&after.output);
                if u.started_at > 0 || u.running() {
                    let s = u.classify();
                    if s != AgentState::Stopped {
                        return s;
                    }
                }
            }
            return AgentState::StartupFailed(
                "systemctl timed out; the start could not be confirmed".into(),
            );
        };
        if !o.kick.succeeded() {
            let out = o.kick.output.trim();
            let detail = if out.is_empty() {
                String::new()
            } else {
                format!(": {out}")
            };
            return AgentState::StartupFailed(format!(
                "systemctl {verb} failed ({}){detail}",
                o.kick.status
            ));
        }
        // An unsettled observation may show an older run's exit, which says nothing about this start.
        if !o.settled {
            return if o.state.in_progress() {
                AgentState::Starting
            } else {
                AgentState::StartupFailed(format!("no start was seen within {window:?}"))
            };
        }
        match o.state.classify() {
            AgentState::Stopped => {
                AgentState::StartupFailed("it exited right after starting (code 0)".into())
            }
            s => s,
        }
    }

    /// Runs `systemctl <verb>` and watches the unit's next main-process start for up to `window`. Settled: a new start
    /// that exited, or has run ≥ 1 s. None if a systemctl call timed out.
    fn observe(&self, verb: &str, window: Duration) -> Option<Observation> {
        let first = self.show();
        if first.timed_out() {
            return None;
        }
        let before = UnitState::parse(&first.output).started_at;
        let began = Instant::now();
        let kick = self.systemctl(&[verb, AGENT_UNIT]);
        if kick.timed_out() {
            return None;
        }
        if kick.succeeded() {
            while began.elapsed() < window {
                let p = self.show();
                if p.timed_out() {
                    return None;
                }
                let u = UnitState::parse(&p.output);
                if u.started_at != before
                    && (u.exited() || (u.running() && began.elapsed() >= Duration::from_secs(1)))
                {
                    return Some(Observation {
                        state: u,
                        settled: true,
                        kick,
                    });
                }
                thread::sleep(Duration::from_millis(100));
            }
        }
        let last = self.show();
        if last.timed_out() {
            return None;
        }
        Some(Observation {
            state: UnitState::parse(&last.output),
            settled: false,
            kick,
        })
    }

    // MARK: after an app update

    /// Reloads a unit file that changed since the user manager loaded it (a package upgrade) and restarts a running
    /// agent onto it, verified. Serialised across processes (the app at launch, `keyloom agent …`) by a lock; the
    /// unit is re-read once the lock is held, so a second reconcile after the first is a no-op.
    pub fn reconcile(&self) -> Result<ReconcileResult, AgentServiceError> {
        self.reconcile_with(LOCK_TIMEOUT, START_WINDOW)
    }

    pub(crate) fn reconcile_with(
        &self,
        lock_timeout: Duration,
        window: Duration,
    ) -> Result<ReconcileResult, AgentServiceError> {
        let u = self.unit()?;
        if !u.is_installed() {
            return Ok(ReconcileResult::NotRegistered);
        }
        if u.is_masked() {
            return Ok(ReconcileResult::Masked);
        }
        let _lock = acquire_lock(&self.lock_path(), lock_timeout)?; // released on drop (or process exit)
        let u = self.unit()?;
        if !u.need_daemon_reload {
            return Ok(ReconcileResult::UpToDate);
        }
        let r = self.systemctl(&["daemon-reload"]);
        if !r.succeeded() {
            return Err(AgentServiceError::new(format!(
                "Could not reload the systemd user manager after an update: {}",
                r.output.trim()
            )));
        }
        if !u.running() {
            return Ok(ReconcileResult::UpToDate);
        }
        match self.verified_start(true, window) {
            // Exit 77 counts: it ran (macOS accepts it the same way).
            AgentState::Running { .. } | AgentState::PermissionDenied => {
                Ok(ReconcileResult::Restarted)
            }
            AgentState::Starting => Err(AgentServiceError::new(
                "Could not confirm that the background agent started; Keyloom checks again next time.",
            )),
            s => Err(AgentServiceError::new(format!(
                "The updated background agent did not start ({s}); run `keyloom agent start` again or reinstall Keyloom."
            ))),
        }
    }

    /// After an update, an agent of the previous version can still be running. `agent_version` is what the running
    /// agent reports over IPC; if it differs from `app_version`, the agent is restarted and the start's result
    /// returned (show `VERSION_MISMATCH_MESSAGE`). None: nothing to do. The caller restarts at most once per launch,
    /// as macOS does.
    pub fn recover_version_mismatch(
        &self,
        agent_version: &str,
        app_version: &str,
    ) -> Option<AgentState> {
        if agent_version.is_empty() || agent_version == app_version || !self.is_running() {
            return None;
        }
        Some(self.restart())
    }

    fn lock_path(&self) -> PathBuf {
        self.paths.runtime.join("agent-reconcile.lock")
    }

    // MARK: inputd (onboarding)

    pub fn inputd_state(&self) -> InputdState {
        let r = self
            .runner
            .run("systemctl", &["is-active", INPUTD_UNIT], SYSTEMCTL_TIMEOUT);
        let out = r.output.trim();
        match r.status {
            0 => InputdState::Active,
            _ if r.timed_out() || r.status < 0 || out.is_empty() || out.contains(' ') => {
                InputdState::Unknown(if out.is_empty() {
                    format!("systemctl exited with {}", r.status)
                } else {
                    out.to_string()
                })
            }
            _ => InputdState::Inactive(out.to_string()),
        }
    }

    // MARK: crash-loop state (written by the agent, see start_history)

    /// True if the agent last stopped itself because systemd kept restarting it after crashes.
    pub fn stopped_after_crash_loop(&self) -> bool {
        AgentStateFile::exists(&self.paths.data.join("agent-crash-loop"))
    }

    pub fn clear_crash_loop(&self) {
        for name in ["agent-starts", "agent-crash-loop"] {
            AgentStateFile::remove(&self.paths.data.join(name));
        }
    }

    /// "Open Keyloom at login".
    pub fn autostart(&self) -> Autostart {
        Autostart::new(&self.paths)
    }
}

struct Observation {
    state: UnitState,
    settled: bool,
    kick: CommandOutput,
}

fn state_from(show: &CommandOutput, crash_loop: bool) -> AgentState {
    if !show.succeeded() {
        return AgentState::StartupFailed(format!(
            "could not read the unit state: {}",
            show.output.trim()
        ));
    }
    let u = UnitState::parse(&show.output);
    if !u.is_installed() {
        return AgentState::Stopped;
    }
    let s = u.classify();
    if s.is_running() || s == AgentState::Starting {
        return s;
    }
    if u.need_daemon_reload {
        return AgentState::ReconciliationRequired(
            "the agent's unit file changed since systemd loaded it; run `keyloom agent start` or open Keyloom"
                .into(),
        );
    }
    if crash_loop && s == AgentState::Stopped {
        return AgentState::Terminated(CRASH_LOOP.into());
    }
    s
}

/// Exclusive `flock` on a file the caller keeps open; bounded: non-blocking attempts until the deadline.
fn acquire_lock(path: &Path, timeout: Duration) -> Result<File, AgentServiceError> {
    if let Some(dir) = path.parent() {
        let _ = fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir);
    }
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(path)
        .map_err(|e| AgentServiceError::new(format!("Cannot open {}: {e}", path.display())))?;
    let deadline = Instant::now() + timeout;
    loop {
        // SAFETY: flock on a descriptor this function owns.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
            return Ok(file);
        }
        if Instant::now() >= deadline {
            return Err(AgentServiceError::new(
                "Another Keyloom process is updating the background agent; try again in a minute.",
            ));
        }
        thread::sleep(Duration::from_millis(100));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::TIMED_OUT;
    use crate::unit::tests::show;
    use std::collections::{HashMap, VecDeque};
    use std::sync::Mutex;

    /// A fake `systemctl`: `show` returns the next scripted reply (the last one repeats) or, with no script, renders
    /// `model`; `start`/`restart` replace `model` with `after_start` and a fresh start stamp; `daemon-reload` clears
    /// NeedDaemonReload. `replies` override any verb.
    #[derive(Default)]
    struct Fake {
        inner: Mutex<FakeState>,
    }

    #[derive(Default)]
    struct FakeState {
        script: VecDeque<String>,
        model: UnitState,
        after_start: UnitState,
        replies: HashMap<String, CommandOutput>,
        calls: Vec<Vec<String>>,
    }

    fn render(u: &UnitState) -> String {
        format!(
            "LoadState={}\nActiveState={}\nSubState={}\nUnitFileState={}\nMainPID={}\nExecMainCode={}\n\
             ExecMainStatus={}\nResult={}\nNeedDaemonReload={}\nExecMainStartTimestampMonotonic={}\n",
            u.load_state,
            u.active_state,
            u.sub_state,
            u.unit_file_state,
            u.main_pid,
            u.exec_main_code,
            u.exec_main_status,
            u.result,
            if u.need_daemon_reload { "yes" } else { "no" },
            u.started_at
        )
    }

    impl CommandRunner for Fake {
        fn run(&self, program: &str, args: &[&str], _: Duration) -> CommandOutput {
            assert_eq!(program, "systemctl");
            let mut s = self.inner.lock().unwrap();
            s.calls.push(args.iter().map(|a| a.to_string()).collect());
            let verb = args
                .iter()
                .find(|a| !a.starts_with('-'))
                .copied()
                .unwrap_or("");
            if let Some(r) = s.replies.get(verb) {
                return r.clone();
            }
            match verb {
                "show" => {
                    let out = if s.script.len() > 1 {
                        s.script.pop_front().unwrap()
                    } else if let Some(last) = s.script.front() {
                        last.clone()
                    } else {
                        render(&s.model)
                    };
                    CommandOutput::new(0, out)
                }
                "start" | "restart" => {
                    let stamp = s.model.started_at + 1;
                    s.model = UnitState {
                        started_at: stamp,
                        need_daemon_reload: s.model.need_daemon_reload,
                        ..s.after_start.clone()
                    };
                    CommandOutput::new(0, "")
                }
                "daemon-reload" => {
                    s.model.need_daemon_reload = false;
                    CommandOutput::new(0, "")
                }
                "enable" | "disable" => {
                    s.model.unit_file_state = if verb == "enable" {
                        "enabled"
                    } else {
                        "disabled"
                    }
                    .into();
                    CommandOutput::new(0, "")
                }
                _ => CommandOutput::new(0, ""),
            }
        }
    }

    impl Fake {
        fn scripted(shows: &[String]) -> Self {
            let f = Fake::default();
            f.inner.lock().unwrap().script = shows.iter().cloned().collect();
            f
        }
        fn modelled(model: UnitState, after_start: UnitState) -> Self {
            let f = Fake::default();
            {
                let mut s = f.inner.lock().unwrap();
                s.model = model;
                s.after_start = after_start;
            }
            f
        }
        fn reply(self, verb: &str, r: CommandOutput) -> Self {
            self.inner.lock().unwrap().replies.insert(verb.into(), r);
            self
        }
        fn verbs(&self, verb: &str) -> Vec<Vec<String>> {
            let s = self.inner.lock().unwrap();
            s.calls
                .iter()
                .filter(|c| c.iter().any(|a| a == verb))
                .cloned()
                .collect()
        }
    }

    fn unit(active: &str, sub: &str) -> UnitState {
        UnitState {
            load_state: "loaded".into(),
            active_state: active.into(),
            sub_state: sub.into(),
            unit_file_state: "enabled".into(),
            result: "success".into(),
            ..Default::default()
        }
    }
    fn running(pid: i32) -> UnitState {
        UnitState {
            main_pid: pid,
            ..unit("active", "running")
        }
    }

    fn idle() -> String {
        show("inactive", "dead", "success", 0, 0, 0, 0)
    }

    fn service<'a>(fake: &'a Fake, root: &Path) -> AgentService<&'a Fake> {
        AgentService::new(
            fake,
            Paths::from_env(|k| (k == "KEYLOOM_HOME").then(|| root.to_path_buf())),
        )
    }

    fn start(fake: &Fake, restart: bool, window: Duration) -> AgentState {
        let dir = tempfile::tempdir().unwrap();
        service(fake, dir.path()).verified_start(restart, window)
    }

    const W: Duration = Duration::from_secs(3);

    #[test]
    fn start_is_running_only_after_the_start_settles() {
        let fake = Fake::scripted(&[
            idle(),
            idle(),
            show("activating", "start", "success", 0, 0, 1, 0),
            show("active", "running", "success", 0, 0, 1, 42),
        ]);
        let began = Instant::now();
        assert_eq!(
            start(&fake, false, W),
            AgentState::Running { pid: Some(42) }
        );
        assert!(began.elapsed() >= Duration::from_secs(1)); // ran ≥ 1 s, not merely started
        assert_eq!(fake.verbs("start"), [["--user", "start", AGENT_UNIT]]);
    }

    #[test]
    fn already_running_is_reported_without_a_start() {
        let fake = Fake::scripted(&[show("active", "running", "success", 0, 0, 3, 7)]);
        assert_eq!(start(&fake, false, W), AgentState::Running { pid: Some(7) });
        assert!(fake.verbs("start").is_empty());
    }

    #[test]
    fn crash_right_after_start_is_terminated() {
        let fake = Fake::scripted(&[
            idle(),
            idle(),
            show("failed", "failed", "core-dump", 3, 11, 1, 0),
        ]);
        assert_eq!(
            start(&fake, false, W),
            AgentState::Terminated("crashed (SIGSEGV)".into())
        );
        // with Restart=on-failure the crash is seen while systemd waits to restart it
        let fake = Fake::scripted(&[
            idle(),
            idle(),
            show("activating", "auto-restart", "signal", 2, 11, 1, 0),
        ]);
        assert_eq!(
            start(&fake, false, W),
            AgentState::Terminated("crashed (SIGSEGV)".into())
        );
    }

    #[test]
    fn exit_77_is_permission_denied() {
        let fake = Fake::scripted(&[
            idle(),
            idle(),
            show("failed", "failed", "exit-code", 1, 77, 1, 0),
        ]);
        assert_eq!(start(&fake, false, W), AgentState::PermissionDenied);
    }

    #[test]
    fn other_exits_are_startup_failures() {
        let one = Fake::scripted(&[
            idle(),
            idle(),
            show("failed", "failed", "exit-code", 1, 1, 1, 0),
        ]);
        assert_eq!(
            start(&one, false, W),
            AgentState::StartupFailed("exited with code 1".into())
        );
        let zero = Fake::scripted(&[
            idle(),
            idle(),
            show("inactive", "dead", "success", 1, 0, 1, 0),
        ]);
        assert_eq!(
            start(&zero, false, W),
            AgentState::StartupFailed("it exited right after starting (code 0)".into())
        );
    }

    #[test]
    fn systemctl_timeout_is_startup_failed() {
        let fake = Fake::scripted(&[idle()]).reply(
            "start",
            CommandOutput::new(TIMED_OUT, "systemctl start timed out after 5 s"),
        );
        assert!(matches!(
            start(&fake, false, W),
            AgentState::StartupFailed(_)
        ));
    }

    #[test]
    fn refused_start_is_startup_failed_with_its_output() {
        let fake = Fake::scripted(&[idle()]).reply(
            "start",
            CommandOutput::new(1, "Unit keyloom-agent.service is masked.\n"),
        );
        assert_eq!(
            start(&fake, false, Duration::from_millis(300)),
            AgentState::StartupFailed(
                "systemctl start failed (1): Unit keyloom-agent.service is masked.".into()
            )
        );
    }

    #[test]
    fn stale_exit_of_an_older_run_is_not_judged() {
        let old = show("failed", "failed", "exit-code", 1, 77, 2, 0); // no new start: says nothing about this one
        assert!(matches!(
            start(&Fake::scripted(&[old]), false, Duration::from_millis(300)),
            AgentState::StartupFailed(d) if d.starts_with("no start was seen")
        ));
    }

    #[test]
    fn unsettled_start_is_starting() {
        let fake = Fake::scripted(&[
            idle(),
            idle(),
            show("activating", "start", "success", 0, 0, 1, 0),
        ]);
        assert_eq!(
            start(&fake, false, Duration::from_millis(300)),
            AgentState::Starting
        );
    }

    #[test]
    fn restart_is_verified_too() {
        let fake = Fake::scripted(&[
            show("active", "running", "success", 0, 0, 1, 5),
            show("failed", "failed", "exit-code", 1, 77, 2, 0),
        ]);
        assert_eq!(start(&fake, true, W), AgentState::PermissionDenied);
        assert_eq!(fake.verbs("restart"), [["--user", "restart", AGENT_UNIT]]);
    }

    /// A timeout during the start watch still reports exit 77, read from one more bounded show.
    #[test]
    fn timed_out_start_reports_the_exit_it_can_still_see() {
        let fake = Fake::scripted(&[idle(), show("failed", "failed", "exit-code", 1, 77, 1, 0)])
            .reply("start", CommandOutput::new(TIMED_OUT, "timed out"));
        assert_eq!(
            start(&fake, false, Duration::from_millis(200)),
            AgentState::PermissionDenied
        );
    }

    #[test]
    fn passive_state_from_systemd() {
        let state = |out: String, status: i32, crash_loop: bool| {
            state_from(&CommandOutput::new(status, out), crash_loop)
        };
        assert_eq!(
            state(show("active", "running", "success", 0, 0, 1, 9), 0, false),
            AgentState::Running { pid: Some(9) }
        );
        assert_eq!(state(idle(), 0, false), AgentState::Stopped);
        assert_eq!(
            state("LoadState=not-found\n".into(), 0, false),
            AgentState::Stopped
        );
        assert_eq!(
            state(show("activating", "start", "success", 0, 0, 1, 0), 0, false),
            AgentState::Starting
        );
        assert_eq!(
            state(show("failed", "failed", "exit-code", 1, 77, 1, 0), 0, false),
            AgentState::PermissionDenied
        );
        assert_eq!(
            state(show("inactive", "dead", "success", 1, 0, 4, 0), 0, true),
            AgentState::Terminated(CRASH_LOOP.into())
        );
        let stale = idle().replace("NeedDaemonReload=no", "NeedDaemonReload=yes");
        assert!(matches!(
            state(stale.clone(), 0, false),
            AgentState::ReconciliationRequired(_)
        ));
        // an old agent still runs
        let running_stale = stale
            .replace("ActiveState=inactive", "ActiveState=active")
            .replace("MainPID=0", "MainPID=3");
        assert_eq!(
            state(running_stale, 0, false),
            AgentState::Running { pid: Some(3) }
        );
        assert!(matches!(
            state("timed out".into(), TIMED_OUT, false),
            AgentState::StartupFailed(_)
        ));
        assert!(matches!(
            state("Failed to connect to bus".into(), 1, false),
            AgentState::StartupFailed(d) if d.contains("Failed to connect to bus")
        ));
    }

    #[test]
    fn start_clears_the_crash_loop_and_reloads_a_changed_unit() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Fake::modelled(
            UnitState {
                need_daemon_reload: true,
                ..unit("inactive", "dead")
            },
            UnitState {
                exec_main_code: 1,
                exec_main_status: 77,
                result: "exit-code".into(),
                ..unit("failed", "failed")
            },
        );
        let s = service(&fake, dir.path());
        fs::create_dir_all(&s.paths.data).unwrap();
        assert!(AgentStateFile::write(
            &s.paths.data.join("agent-crash-loop"),
            b""
        ));
        assert!(AgentStateFile::write(
            &s.paths.data.join("agent-starts"),
            b"1\n"
        ));
        assert!(s.stopped_after_crash_loop());
        assert_eq!(s.start(), AgentState::PermissionDenied);
        assert!(!s.stopped_after_crash_loop() && !s.paths.data.join("agent-starts").exists());
        assert_eq!(fake.verbs("daemon-reload").len(), 1);
    }

    #[test]
    fn start_of_a_missing_unit_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Fake::scripted(&["LoadState=not-found\n".to_string()]);
        assert!(matches!(
            service(&fake, dir.path()).start(),
            AgentState::StartupFailed(d) if d.contains("not installed")
        ));
        assert!(fake.verbs("start").is_empty());
    }

    // MARK: reconcile

    fn reconcile(fake: &Fake, root: &Path) -> Result<ReconcileResult, AgentServiceError> {
        service(fake, root).reconcile_with(Duration::from_secs(5), W)
    }

    #[test]
    fn up_to_date_unit_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Fake::modelled(running(4), running(5));
        assert_eq!(reconcile(&fake, dir.path()), Ok(ReconcileResult::UpToDate));
        assert!(fake.verbs("restart").is_empty() && fake.verbs("daemon-reload").is_empty());
    }

    #[test]
    fn missing_or_masked_units_are_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let missing = Fake::scripted(&["LoadState=not-found\nNeedDaemonReload=yes\n".to_string()]);
        assert_eq!(
            reconcile(&missing, dir.path()),
            Ok(ReconcileResult::NotRegistered)
        );
        let masked = Fake::scripted(&[
            "LoadState=masked\nUnitFileState=masked\nNeedDaemonReload=yes\n".to_string(),
        ]);
        assert_eq!(reconcile(&masked, dir.path()), Ok(ReconcileResult::Masked));
        assert!(masked.verbs("daemon-reload").is_empty());
    }

    #[test]
    fn changed_unit_is_reloaded_and_the_running_agent_restarted_once() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Fake::modelled(
            UnitState {
                need_daemon_reload: true,
                ..running(4)
            },
            running(5),
        );
        assert_eq!(reconcile(&fake, dir.path()), Ok(ReconcileResult::Restarted));
        assert_eq!(fake.verbs("daemon-reload").len(), 1);
        assert_eq!(fake.verbs("restart").len(), 1);
        assert_eq!(reconcile(&fake, dir.path()), Ok(ReconcileResult::UpToDate)); // repeated: nothing to do
        assert_eq!(fake.verbs("restart").len(), 1);
    }

    #[test]
    fn changed_unit_of_a_stopped_agent_is_only_reloaded() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Fake::modelled(
            UnitState {
                need_daemon_reload: true,
                ..unit("inactive", "dead")
            },
            running(5),
        );
        assert_eq!(reconcile(&fake, dir.path()), Ok(ReconcileResult::UpToDate));
        assert!(fake.verbs("restart").is_empty());
        assert_eq!(fake.verbs("daemon-reload").len(), 1);
    }

    #[test]
    fn failed_reload_or_restart_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Fake::modelled(
            UnitState {
                need_daemon_reload: true,
                ..running(4)
            },
            running(5),
        )
        .reply("daemon-reload", CommandOutput::new(1, "Access denied"));
        let e = reconcile(&fake, dir.path()).unwrap_err();
        assert!(e.message.contains("Access denied"));
        let crashing = UnitState {
            exec_main_code: 2,
            exec_main_status: 11,
            result: "signal".into(),
            ..unit("failed", "failed")
        };
        let fake = Fake::modelled(
            UnitState {
                need_daemon_reload: true,
                ..running(4)
            },
            crashing,
        );
        let e = reconcile(&fake, dir.path()).unwrap_err();
        assert!(
            e.message.contains("did not start") && e.message.contains("SIGSEGV"),
            "{e}"
        );
    }

    #[test]
    fn concurrent_reconciles_restart_exactly_once() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Fake::modelled(
            UnitState {
                need_daemon_reload: true,
                ..running(4)
            },
            running(5),
        );
        let results: Vec<_> = thread::scope(|s| {
            let a = s.spawn(|| reconcile(&fake, dir.path()));
            let b = s.spawn(|| reconcile(&fake, dir.path()));
            [a.join().unwrap(), b.join().unwrap()]
        })
        .into();
        assert_eq!(fake.verbs("restart").len(), 1);
        assert!(
            results.contains(&Ok(ReconcileResult::Restarted))
                && results.contains(&Ok(ReconcileResult::UpToDate))
        );
    }

    #[test]
    fn lock_held_elsewhere_times_out_with_a_clear_error_and_is_released_after() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Fake::modelled(
            UnitState {
                need_daemon_reload: true,
                ..running(4)
            },
            running(5),
        );
        let s = service(&fake, dir.path());
        let held = acquire_lock(&s.lock_path(), Duration::ZERO).unwrap(); // "another process"
        let e = s.reconcile_with(Duration::from_millis(300), W).unwrap_err();
        assert!(e.message.contains("Another Keyloom process"));
        assert!(fake.verbs("daemon-reload").is_empty());
        drop(held);
        assert!(acquire_lock(&s.lock_path(), Duration::ZERO).is_ok());
    }

    // MARK: version mismatch, login, inputd

    #[test]
    fn version_mismatch_restarts_a_running_agent_only() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Fake::modelled(running(4), running(5));
        let s = service(&fake, dir.path());
        assert_eq!(s.recover_version_mismatch("1.0.0", "1.0.0"), None);
        assert_eq!(s.recover_version_mismatch("", "1.0.0"), None);
        assert_eq!(
            s.recover_version_mismatch("0.9.0", "1.0.0"),
            Some(AgentState::Running { pid: Some(5) })
        );
        assert_eq!(fake.verbs("restart").len(), 1);
        let stopped = Fake::modelled(unit("inactive", "dead"), running(5));
        assert_eq!(
            service(&stopped, dir.path()).recover_version_mismatch("0.9.0", "1.0.0"),
            None
        );
        assert!(stopped.verbs("restart").is_empty());
    }

    #[test]
    fn start_at_login_enables_and_disables_the_unit() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Fake::modelled(
            UnitState {
                unit_file_state: "disabled".into(),
                ..unit("inactive", "dead")
            },
            running(5),
        );
        let s = service(&fake, dir.path());
        assert!(!s.starts_at_login());
        assert_eq!(s.describe_login(), "not enabled at login");
        s.set_start_at_login(true).unwrap();
        assert!(s.starts_at_login());
        s.set_start_at_login(true).unwrap(); // idempotent
        assert_eq!(fake.verbs("enable"), [["--user", "enable", AGENT_UNIT]]);
        s.set_start_at_login(false).unwrap();
        assert!(!s.starts_at_login());
        assert!(fake.verbs("start").is_empty()); // never starts the agent now
    }

    #[test]
    fn globally_enabled_unit_cannot_be_disabled_per_user() {
        let dir = tempfile::tempdir().unwrap();
        // the user's disable leaves the package's global enablement in place
        let fake = Fake::modelled(unit("inactive", "dead"), running(5))
            .reply("disable", CommandOutput::new(0, ""));
        let e = service(&fake, dir.path())
            .set_start_at_login(false)
            .unwrap_err();
        assert!(e.message.contains("systemctl --global disable"));
        let refused = Fake::modelled(
            UnitState {
                unit_file_state: "disabled".into(),
                ..unit("inactive", "dead")
            },
            running(5),
        )
        .reply(
            "enable",
            CommandOutput::new(1, "Unit file keyloom-agent.service is masked."),
        );
        let e = service(&refused, dir.path())
            .set_start_at_login(true)
            .unwrap_err();
        assert!(e.message.contains("is masked"));
    }

    #[test]
    fn inputd_state_for_onboarding() {
        let dir = tempfile::tempdir().unwrap();
        let state = |r: CommandOutput| {
            let fake = Fake::default().reply("is-active", r);
            let s = service(&fake, dir.path()).inputd_state();
            assert_eq!(fake.verbs("is-active"), [["is-active", INPUTD_UNIT]]); // system scope, no --user
            s
        };
        assert_eq!(
            state(CommandOutput::new(0, "active\n")),
            InputdState::Active
        );
        assert_eq!(
            state(CommandOutput::new(3, "inactive\n")),
            InputdState::Inactive("inactive".into())
        );
        assert_eq!(
            state(CommandOutput::new(3, "failed\n")),
            InputdState::Inactive("failed".into())
        );
        assert!(matches!(
            state(CommandOutput::new(TIMED_OUT, "timed out")),
            InputdState::Unknown(_)
        ));
        assert!(matches!(
            state(CommandOutput::new(
                1,
                "Failed to connect to bus: No such file or directory"
            )),
            InputdState::Unknown(_)
        ));
        assert!(
            InputdState::Inactive("failed".into())
                .to_string()
                .contains("enable --now keyloom-inputd")
        );
    }

    #[test]
    fn autostart_lives_under_the_service_paths() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Fake::default();
        assert_eq!(
            service(&fake, dir.path()).autostart().dir,
            dir.path().join("autostart")
        );
    }
}
