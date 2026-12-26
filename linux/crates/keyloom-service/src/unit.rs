//! One `systemctl --user show` of a unit, and its mapping onto `AgentState` (the counterpart of parsing
//! `launchctl print` in `AgentService.spawnState` / `classify`).

use crate::state::AgentState;

/// The properties `show` is asked for, in `--property=` form.
pub(crate) const PROPERTIES: &str = "--property=LoadState,ActiveState,SubState,UnitFileState,MainPID,\
ExecMainCode,ExecMainStatus,Result,NeedDaemonReload,ExecMainStartTimestampMonotonic";

/// `ExecMainCode` values (`CLD_*` from waitid(2)).
const CLD_EXITED: i32 = 1;
const CLD_KILLED: i32 = 2;
const CLD_DUMPED: i32 = 3;

/// The fields of `systemctl show` the checks need. Missing or unparsable values keep their defaults.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UnitState {
    /// `loaded`, `not-found`, `masked`, `bad-setting`, …
    pub load_state: String,
    /// `active`, `activating`, `deactivating`, `reloading`, `inactive`, `failed`.
    pub active_state: String,
    /// `running`, `dead`, `failed`, `auto-restart`, `start`, …
    pub sub_state: String,
    /// `enabled`, `enabled-runtime`, `disabled`, `masked`, `static`, `indirect`, …
    pub unit_file_state: String,
    pub main_pid: i32,
    pub exec_main_code: i32,
    /// Exit code (`CLD_EXITED`) or signal number (`CLD_KILLED`, `CLD_DUMPED`) of the last main process.
    pub exec_main_status: i32,
    /// `success`, `exit-code`, `signal`, `core-dump`, `timeout`, `watchdog`, `oom-kill`, `start-limit-hit`, …
    pub result: String,
    pub need_daemon_reload: bool,
    /// CLOCK_MONOTONIC µs of the last main-process start; changes with every spawn (the counterpart of launchd's
    /// `runs`). 0 if it never started.
    pub started_at: u64,
}

impl UnitState {
    pub fn parse(output: &str) -> Self {
        let mut u = UnitState::default();
        for line in output.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim();
            match key {
                "LoadState" => u.load_state = value.into(),
                "ActiveState" => u.active_state = value.into(),
                "SubState" => u.sub_state = value.into(),
                "UnitFileState" => u.unit_file_state = value.into(),
                "MainPID" => u.main_pid = value.parse().unwrap_or(0),
                "ExecMainCode" => u.exec_main_code = value.parse().unwrap_or(0),
                "ExecMainStatus" => u.exec_main_status = value.parse().unwrap_or(0),
                "Result" => u.result = value.into(),
                "NeedDaemonReload" => u.need_daemon_reload = value == "yes",
                "ExecMainStartTimestampMonotonic" => u.started_at = value.parse().unwrap_or(0),
                _ => {}
            }
        }
        u
    }

    pub fn is_installed(&self) -> bool {
        !self.load_state.is_empty() && self.load_state != "not-found"
    }

    pub fn is_masked(&self) -> bool {
        self.load_state == "masked" || self.unit_file_state.starts_with("masked")
    }

    /// Enabled at login (per user, or globally by an administrator).
    pub fn is_enabled(&self) -> bool {
        matches!(self.unit_file_state.as_str(), "enabled" | "enabled-runtime")
    }

    pub fn running(&self) -> bool {
        self.active_state == "active"
    }

    /// The last process is gone: inactive, failed, or waiting for systemd's automatic restart.
    pub fn exited(&self) -> bool {
        matches!(self.active_state.as_str(), "inactive" | "failed")
            || self.sub_state == "auto-restart"
    }

    /// Being started or reloaded (an automatic-restart wait counts as exited: its result says how the last run ended).
    pub fn in_progress(&self) -> bool {
        matches!(self.active_state.as_str(), "activating" | "reloading")
            && self.sub_state != "auto-restart"
    }

    /// The shared state model for one `show` of the agent unit.
    pub fn classify(&self) -> AgentState {
        if self.running() {
            return AgentState::Running {
                pid: (self.main_pid > 0).then_some(self.main_pid),
            };
        }
        if self.in_progress() {
            return AgentState::Starting;
        }
        let result = self.result.as_str();
        match result {
            "start-limit-hit" => {
                return AgentState::Terminated(
                    "systemd stopped restarting it after repeated failures (start-limit-hit)"
                        .into(),
                );
            }
            "oom-kill" => {
                return AgentState::Terminated(
                    "the kernel stopped it: out of memory (oom-kill)".into(),
                );
            }
            "timeout" | "watchdog" => {
                return AgentState::Terminated(format!("systemd stopped it ({result})"));
            }
            _ => {}
        }
        // A SIGTERM from `systemctl stop` is a clean stop (Result=success), not a crash.
        if matches!(self.exec_main_code, CLD_KILLED | CLD_DUMPED) && result != "success" {
            return AgentState::Terminated(format!(
                "crashed ({})",
                signal_name(self.exec_main_status)
            ));
        }
        if self.exec_main_code == CLD_EXITED && self.exec_main_status == 77 {
            return AgentState::PermissionDenied;
        }
        match result {
            "success" | "" => AgentState::Stopped,
            "exit-code" => {
                AgentState::StartupFailed(format!("exited with code {}", self.exec_main_status))
            }
            other => AgentState::StartupFailed(format!("systemd could not start it ({other})")),
        }
    }
}

fn signal_name(n: i32) -> String {
    let name = match n {
        1 => "SIGHUP",
        2 => "SIGINT",
        3 => "SIGQUIT",
        4 => "SIGILL",
        5 => "SIGTRAP",
        6 => "SIGABRT",
        7 => "SIGBUS",
        8 => "SIGFPE",
        9 => "SIGKILL",
        11 => "SIGSEGV",
        13 => "SIGPIPE",
        15 => "SIGTERM",
        31 => "SIGSYS",
        _ => return format!("signal {n}"),
    };
    name.into()
}

/// The agent unit's login state, for Settings (port of `AgentService.describe`).
pub fn describe(u: &UnitState) -> String {
    if !u.is_installed() {
        return "not installed (reinstall Keyloom)".into();
    }
    if u.is_masked() {
        return "masked (run `systemctl --user unmask keyloom-agent` to allow it)".into();
    }
    match u.unit_file_state.as_str() {
        "enabled" | "enabled-runtime" => "enabled at login".into(),
        "disabled" => "not enabled at login".into(),
        "" => "unknown".into(),
        other => format!("not enabled at login (unit state: {other})"),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A `systemctl show` reply. `code`/`status`: ExecMainCode/ExecMainStatus.
    pub(crate) fn show(
        active: &str,
        sub: &str,
        result: &str,
        code: i32,
        status: i32,
        started: u64,
        pid: i32,
    ) -> String {
        format!(
            "LoadState=loaded\nActiveState={active}\nSubState={sub}\nUnitFileState=enabled\nMainPID={pid}\n\
             ExecMainCode={code}\nExecMainStatus={status}\nResult={result}\nNeedDaemonReload=no\n\
             ExecMainStartTimestampMonotonic={started}\n"
        )
    }

    fn classify(s: &str) -> AgentState {
        UnitState::parse(s).classify()
    }

    #[test]
    fn parses_the_properties_and_ignores_the_rest() {
        let u = UnitState::parse(&show("failed", "failed", "exit-code", 1, 77, 42, 0));
        assert_eq!(
            (
                u.exec_main_code,
                u.exec_main_status,
                u.started_at,
                u.main_pid
            ),
            (1, 77, 42, 0)
        );
        assert!(u.exited() && !u.in_progress() && u.is_installed() && u.is_enabled());
        let junk = UnitState::parse("garbage\nMainPID=x\nNeedDaemonReload=yes\nOther=1");
        assert!(junk.need_daemon_reload && junk.main_pid == 0 && !junk.is_installed());
    }

    #[test]
    fn unit_states_map_onto_agent_states() {
        assert_eq!(
            classify(&show("active", "running", "success", 0, 0, 5, 9)),
            AgentState::Running { pid: Some(9) }
        );
        assert_eq!(
            classify(&show("activating", "start", "success", 0, 0, 0, 0)),
            AgentState::Starting
        );
        assert_eq!(
            classify(&show("inactive", "dead", "success", 0, 0, 0, 0)),
            AgentState::Stopped
        );
        // `systemctl stop`: SIGTERM, but a clean stop
        assert_eq!(
            classify(&show("inactive", "dead", "success", 2, 15, 5, 0)),
            AgentState::Stopped
        );
        assert_eq!(
            classify(&show("failed", "failed", "exit-code", 1, 77, 5, 0)),
            AgentState::PermissionDenied
        );
        assert_eq!(
            classify(&show("failed", "failed", "exit-code", 1, 1, 5, 0)),
            AgentState::StartupFailed("exited with code 1".into())
        );
        assert_eq!(
            classify(&show("failed", "failed", "core-dump", 3, 11, 5, 0)),
            AgentState::Terminated("crashed (SIGSEGV)".into())
        );
        // waiting for Restart=on-failure: judged by how the last run ended
        assert_eq!(
            classify(&show("activating", "auto-restart", "signal", 2, 6, 5, 0)),
            AgentState::Terminated("crashed (SIGABRT)".into())
        );
        assert!(matches!(
            classify(&show("failed", "failed", "start-limit-hit", 1, 1, 5, 0)),
            AgentState::Terminated(d) if d.contains("start-limit-hit")
        ));
        assert!(matches!(
            classify(&show("failed", "failed", "oom-kill", 2, 9, 5, 0)),
            AgentState::Terminated(d) if d.contains("out of memory")
        ));
        assert_eq!(
            classify(&show("failed", "failed", "resources", 0, 0, 0, 0)),
            AgentState::StartupFailed("systemd could not start it (resources)".into())
        );
    }

    #[test]
    fn describes_the_login_state() {
        let d = |s: &str| describe(&UnitState::parse(s));
        assert_eq!(
            d("LoadState=loaded\nUnitFileState=enabled"),
            "enabled at login"
        );
        assert_eq!(
            d("LoadState=loaded\nUnitFileState=disabled"),
            "not enabled at login"
        );
        assert!(d("LoadState=masked\nUnitFileState=masked").starts_with("masked"));
        assert!(d("LoadState=not-found").starts_with("not installed"));
        assert!(d("LoadState=loaded\nUnitFileState=static").contains("static"));
    }
}
