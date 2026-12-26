//! The one agent state model the CLI, the app and `AgentService` report. Port of `AgentState.swift`. Two sources map
//! onto it: systemd's unit state (`AgentService::state`, `start`) and the agent's own published status (`published`).

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentState {
    /// systemd is starting it, or a start was seen but hadn't settled when the check ended.
    Starting,
    /// Running and past launch (≥ 1 s, or it published its own status). The pid is None when unknown.
    Running { pid: Option<i32> },
    /// Not running and nothing went wrong: never started, stopped by the user, or exited cleanly.
    Stopped,
    /// Exited 77 or published "inputd refused": keyloom-inputd refused the agent or isn't running (the Linux
    /// counterpart of Input Monitoring being off).
    PermissionDenied,
    /// A start didn't produce a running agent: systemctl failed or timed out, no start was seen, or it exited with an
    /// error.
    StartupFailed(String),
    /// Killed by the system (OOM, watchdog, start limit), crashed, or stopped itself after repeated crashes.
    Terminated(String),
    /// The unit file changed since the user manager loaded it (`NeedDaemonReload`): `keyloom agent start` reloads.
    ReconciliationRequired(String),
}

impl AgentState {
    pub fn is_running(&self) -> bool {
        matches!(self, AgentState::Running { .. })
    }

    /// From the agent's published status (`AgentStatus`, the runtime state file). The caller checks that `pid` is
    /// alive before passing `running`.
    pub fn published(running: bool, pid: i32, inputd_refused: bool, crash_loop: bool) -> Self {
        if running {
            return AgentState::Running {
                pid: (pid > 0).then_some(pid),
            };
        }
        if inputd_refused {
            return AgentState::PermissionDenied;
        }
        if crash_loop {
            return AgentState::Terminated(CRASH_LOOP.into());
        }
        AgentState::Stopped
    }
}

pub(crate) const CRASH_LOOP: &str = "stopped itself after repeated crashes";

/// One line for the CLI and logs.
impl fmt::Display for AgentState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AgentState::Starting => {
                f.write_str("starting (not confirmed yet; check `keyloom agent status`)")
            }
            AgentState::Running { pid: Some(pid) } => write!(f, "running (pid {pid})"),
            AgentState::Running { pid: None } => f.write_str("running"),
            AgentState::Stopped => f.write_str("not running"),
            AgentState::PermissionDenied => f.write_str(
                "not running: keyloom-inputd refused the agent or isn't running \
                 (check `systemctl status keyloom-inputd`)",
            ),
            AgentState::StartupFailed(d) => write!(f, "failed to start: {d}"),
            AgentState::Terminated(d) => write!(f, "terminated: {d}"),
            AgentState::ReconciliationRequired(d) => write!(f, "needs re-registration: {d}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn published_status_maps_onto_the_same_model() {
        assert_eq!(
            AgentState::published(true, 3, false, false),
            AgentState::Running { pid: Some(3) }
        );
        assert_eq!(
            AgentState::published(true, 0, false, false),
            AgentState::Running { pid: None }
        );
        assert_eq!(
            AgentState::published(false, 0, true, false),
            AgentState::PermissionDenied
        );
        assert!(!AgentState::published(false, 0, false, true).is_running());
        assert_eq!(
            AgentState::published(false, 0, false, false),
            AgentState::Stopped
        );
    }

    #[test]
    fn descriptions() {
        assert_eq!(
            AgentState::Running { pid: Some(9) }.to_string(),
            "running (pid 9)"
        );
        assert_eq!(AgentState::Stopped.to_string(), "not running");
        assert_eq!(
            AgentState::StartupFailed("x".into()).to_string(),
            "failed to start: x"
        );
        assert!(
            AgentState::PermissionDenied
                .to_string()
                .contains("keyloom-inputd")
        );
    }
}
