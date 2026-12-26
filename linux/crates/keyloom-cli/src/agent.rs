//! The agent from the CLI: its published status (`status`, `doctor`, `reload`, `restore`), its live index over the
//! agent socket, and `keyloom agent …` through systemd (`keyloom-service`), where macOS uses launchd.

use std::io::Write;
use std::time::{Duration, Instant};

use keyloom_core::{AgentStatus, Paths, isolation};
use keyloom_ipc::agent::{AgentClient, REQUEST_TIMEOUT, Reply, Request};
use keyloom_service::{AgentService, AgentState, CommandRunner};
use keyloom_storage::TestIsolation;

use crate::{CliResult, ExitCode, Failure};

/// A test-isolation session: the storage marker (as on macOS), or `KEYLOOM_HOME`. `KEYLOOM_HOME` moves the database,
/// socket and state files, but not the systemd user unit or the Secret Service, so those must not be changed from it.
pub fn isolated() -> bool {
    isolated_with(
        TestIsolation::is_active(),
        std::env::var_os("KEYLOOM_HOME").is_some_and(|v| !v.is_empty()),
    )
}

pub fn isolated_with(marker_active: bool, keyloom_home: bool) -> bool {
    marker_active || keyloom_home
}

/// The agent's state from its own published status file (no systemctl, no connection), the same source the app uses.
/// `status`, `doctor`, `reload` and `restore` report it; `keyloom agent …` asks systemd instead.
pub fn published_state() -> AgentState {
    published_state_from(
        AgentStatus::load(&Paths::resolve().agent_state()),
        pid_alive,
    )
}

pub fn published_state_from(
    status: Option<AgentStatus>,
    alive: impl Fn(i32) -> bool,
) -> AgentState {
    let Some(s) = status else {
        return AgentState::Stopped;
    };
    // Spoofable and not republished after a crash: only a live pid counts as running (pid ≤ 0 would address groups).
    let running = s.running && s.pid > 0 && alive(s.pid);
    AgentState::published(running, s.pid, s.input_monitoring_denied, s.crash_loop)
}

fn pid_alive(pid: i32) -> bool {
    rustix::process::Pid::from_raw(pid)
        .is_some_and(|p| rustix::process::test_kill_process(p).is_ok())
}

/// (snippets in the index, reload generation) from the running agent, None if it doesn't answer.
pub fn agent_index() -> Option<(usize, u64)> {
    agent_index_at(&Paths::resolve().agent_socket())
}

fn agent_index_at(socket: &std::path::Path) -> Option<(usize, u64)> {
    let mut client = AgentClient::connect(socket).ok()?;
    match client.call(&Request::Status, REQUEST_TIMEOUT).ok()? {
        Reply::Status(s) => Some((s.snippet_count, s.generation)),
        _ => None,
    }
}

/// `reload --wait`: asks the agent to reload over its socket; it answers once that reload is done.
pub fn reload_and_wait(timeout: f64) -> CliResult<(usize, u64, f64)> {
    reload_and_wait_at(&Paths::resolve().agent_socket(), timeout)
}

fn reload_and_wait_at(socket: &std::path::Path, timeout: f64) -> CliResult<(usize, u64, f64)> {
    let timed_out = || {
        Failure::new(
            ExitCode::Error,
            format!(
                "agent did not reload within {} s",
                crate::args::swift_double(timeout)
            ),
        )
    };
    let start = Instant::now();
    let mut client = AgentClient::connect(socket)
        .map_err(|e| Failure::new(ExitCode::Error, format!("cannot reach the agent: {e}")))?;
    match client.call(&Request::Reload, Duration::from_secs_f64(timeout)) {
        Ok(Reply::Reloaded {
            generation,
            snippet_count,
        }) => Ok((
            snippet_count,
            generation,
            start.elapsed().as_secs_f64() * 1000.0,
        )),
        Ok(Reply::Error { message }) => Err(Failure::new(
            ExitCode::Error,
            format!("agent reload failed: {message}"),
        )),
        Ok(_) => Err(Failure::new(
            ExitCode::Error,
            "unexpected reply from the agent",
        )),
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
            ) =>
        {
            Err(timed_out())
        }
        Err(e) => Err(Failure::new(
            ExitCode::Error,
            format!("cannot reach the agent: {e}"),
        )),
    }
}

const ACTIONS: [&str; 7] = [
    "status",
    "start",
    "stop",
    "restart",
    "enable",
    "disable",
    "uninstall",
];

/// `keyloom agent <action>`. macOS's login items and launchd jobs map onto the systemd user unit: enable/disable =
/// `systemctl --user enable/disable`; there is no per-user registration to remove, so `uninstall` stops the agent and
/// turns off start at login.
pub fn agent_command<R: CommandRunner>(
    raw: &[String],
    service: &AgentService<R>,
    isolated: bool,
    out: &mut dyn Write,
) -> CliResult {
    let usage = || {
        Failure::new(
            ExitCode::Usage,
            "usage: keyloom agent status|start|stop|restart|enable|disable|uninstall",
        )
    };
    let [action] = raw else {
        return Err(usage());
    };
    let action = action.as_str();
    if !ACTIONS.contains(&action) {
        return Err(Failure::new(
            ExitCode::Usage,
            format!("unknown agent action {action}"),
        ));
    }
    // Before anything else: an isolated session never changes the production agent service or start at login.
    if !isolation::allows_agent_command(action, isolated) {
        return Err(Failure::new(
            ExitCode::Error,
            format!(
                "refusing `agent {action}` during a test-isolation session: it would change the production \
                 background agent or its start at login (only `agent status` and `agent stop` are allowed)"
            ),
        ));
    }
    let err = |m: String| Failure::new(ExitCode::Error, m);
    let mut say = |line: String| {
        writeln!(out, "{line}").map_err(|e| err(format!("cannot write output: {e}")))
    };
    // start/restart print what the start produced, never just that systemctl accepted it; non-zero unless running.
    let report = |state: AgentState| -> CliResult<String> {
        if state.is_running() {
            Ok(format!("agent {state}"))
        } else {
            Err(err(format!("agent {state}")))
        }
    };
    // A unit file changed by a package upgrade is reloaded before relying on it.
    if action == "start" || action == "restart" {
        service.reconcile().map_err(|e| {
            err(format!(
                "agent {}",
                AgentState::ReconciliationRequired(e.message)
            ))
        })?;
    }
    match action {
        "status" => {
            match service.unit() {
                Ok(u) => {
                    say(format!(
                        "background: {}",
                        if u.is_installed() {
                            "installed".to_string()
                        } else {
                            keyloom_service::describe(&u)
                        }
                    ))?;
                    say(format!(
                        "at login:   {}",
                        if u.is_enabled() {
                            "starts at login"
                        } else {
                            "doesn't start at login"
                        }
                    ))?;
                    say(format!(
                        "systemd:    {}",
                        if u.load_state == "loaded" {
                            "unit loaded".to_string()
                        } else if u.load_state.is_empty() {
                            "unit not loaded".to_string()
                        } else {
                            format!("unit not loaded ({})", u.load_state)
                        }
                    ))?;
                }
                Err(e) => say(format!("background: {}", e.message))?,
            }
            say(format!("process:    {}", service.state()))?;
            say(format!("inputd:     {}", service.inputd_state()))?;
            if service.stopped_after_crash_loop() {
                say("note:       stopped itself after repeated crashes; `keyloom agent start` retries".into())?;
            }
        }
        "enable" => {
            service
                .set_start_at_login(true)
                .map_err(|e| err(e.message))?;
            say(if service.starts_at_login() {
                "agent starts at login".to_string()
            } else {
                format!("agent login start: {}", service.describe_login())
            })?;
            say(if service.is_running() {
                "agent running".into()
            } else {
                "agent not running (start it with `keyloom agent start`)".into()
            })?;
        }
        "disable" => {
            service
                .set_start_at_login(false)
                .map_err(|e| err(e.message))?;
            say(
                "agent no longer starts at login (still startable with `keyloom agent start`)"
                    .into(),
            )?;
        }
        "uninstall" => {
            let stop = service.stop();
            if !stop.succeeded() {
                return Err(err(format!(
                    "systemctl failed ({}): {}",
                    stop.status,
                    stop.output.trim()
                )));
            }
            service
                .set_start_at_login(false)
                .map_err(|e| err(e.message))?;
            say("background agent stopped and no longer starts at login; open Keyloom to set it up again".into())?;
        }
        "start" => say(report(service.start())?)?,
        "stop" => {
            let r = service.stop();
            if !r.succeeded() {
                return Err(err(format!(
                    "systemctl failed ({}): {}",
                    r.status,
                    r.output.trim()
                )));
            }
            say("agent stopped (it starts again at login or with `keyloom agent start`)".into())?;
        }
        "restart" => say(report(service.restart())?)?,
        _ => return Err(usage()),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use keyloom_service::CommandOutput;
    use std::cell::RefCell;

    /// Answers `systemctl` calls from a script and records them; never runs anything.
    struct FakeRunner {
        show: String,
        calls: RefCell<Vec<String>>,
        fail: Option<&'static str>,
    }

    impl FakeRunner {
        fn new(active: &str, file_state: &str) -> Self {
            FakeRunner {
                show: format!(
                    "LoadState=loaded\nActiveState={active}\nSubState=running\nUnitFileState={file_state}\nMainPID=42\n\
                     ExecMainCode=0\nExecMainStatus=0\nResult=success\nNeedDaemonReload=no\n\
                     ExecMainStartTimestampMonotonic=5\n"
                ),
                calls: RefCell::new(Vec::new()),
                fail: None,
            }
        }
    }

    impl CommandRunner for FakeRunner {
        fn run(&self, program: &str, args: &[&str], _: Duration) -> CommandOutput {
            let call = format!("{program} {}", args.join(" "));
            self.calls.borrow_mut().push(call.clone());
            if let Some(verb) = self.fail
                && call.contains(verb)
            {
                return CommandOutput::new(1, "Access denied");
            }
            if args.contains(&"show") {
                return CommandOutput::new(0, self.show.clone());
            }
            if args.contains(&"is-active") {
                return CommandOutput::new(0, "active\n");
            }
            CommandOutput::new(0, "")
        }
    }

    fn run(runner: &FakeRunner, action: &[&str], isolated: bool) -> (CliResult, String) {
        let home = tempfile::tempdir().unwrap();
        let paths = Paths::from_env(|k| (k == "KEYLOOM_HOME").then(|| home.path().to_path_buf()));
        let service = AgentService::new(runner, paths);
        let raw: Vec<String> = action.iter().map(|s| s.to_string()).collect();
        let mut out = Vec::new();
        let r = agent_command(&raw, &service, isolated, &mut out);
        (r, String::from_utf8(out).unwrap())
    }

    #[test]
    fn usage_and_unknown_actions() {
        let r = FakeRunner::new("active", "enabled");
        assert_eq!(run(&r, &[], false).0.unwrap_err().code, ExitCode::Usage);
        assert_eq!(
            run(&r, &["start", "now"], false).0.unwrap_err().code,
            ExitCode::Usage
        );
        let e = run(&r, &["bogus"], false).0.unwrap_err();
        assert_eq!(
            (e.code, e.message.as_str()),
            (ExitCode::Usage, "unknown agent action bogus")
        );
        assert!(r.calls.borrow().is_empty());
    }

    #[test]
    fn isolation_allows_only_status_and_stop_without_touching_systemd_otherwise() {
        for action in ["start", "restart", "enable", "disable", "uninstall"] {
            let r = FakeRunner::new("active", "enabled");
            let e = run(&r, &[action], true).0.unwrap_err();
            assert_eq!(e.code, ExitCode::Error, "{action}");
            assert!(e.message.starts_with(&format!("refusing `agent {action}`")));
            assert!(r.calls.borrow().is_empty(), "{action} ran systemctl");
        }
        let r = FakeRunner::new("active", "enabled");
        assert!(run(&r, &["status"], true).0.is_ok());
        assert!(run(&r, &["stop"], true).0.is_ok());
        assert!(
            isolated_with(false, true)
                && isolated_with(true, false)
                && !isolated_with(false, false)
        );
    }

    #[test]
    fn status_reports_unit_login_process_and_inputd() {
        let r = FakeRunner::new("active", "enabled");
        let (res, out) = run(&r, &["status"], false);
        res.unwrap();
        assert_eq!(
            out,
            "background: installed\nat login:   starts at login\nsystemd:    unit loaded\n\
             process:    running (pid 42)\ninputd:     keyloom-inputd is running\n"
        );
        assert!(r.calls.borrow().iter().all(|c| c.starts_with("systemctl")));
    }

    #[test]
    fn stop_reports_systemctl_failures() {
        let r = FakeRunner::new("active", "enabled");
        let (res, out) = run(&r, &["stop"], false);
        res.unwrap();
        assert_eq!(
            out,
            "agent stopped (it starts again at login or with `keyloom agent start`)\n"
        );
        assert!(
            r.calls
                .borrow()
                .contains(&"systemctl --user stop keyloom-agent.service".to_string())
        );
        let mut failing = FakeRunner::new("active", "enabled");
        failing.fail = Some(" stop ");
        let e = run(&failing, &["stop"], false).0.unwrap_err();
        assert_eq!(e.message, "systemctl failed (1): Access denied");
    }

    #[test]
    fn start_of_a_running_agent_reports_it_running() {
        let r = FakeRunner::new("active", "enabled");
        let (res, out) = run(&r, &["start"], false);
        res.unwrap();
        assert_eq!(out, "agent running (pid 42)\n");
    }

    #[test]
    fn enable_and_disable_use_systemctl_enable() {
        let r = FakeRunner::new("active", "disabled");
        let (res, out) = run(&r, &["enable"], false);
        res.unwrap();
        assert!(
            r.calls
                .borrow()
                .contains(&"systemctl --user enable keyloom-agent.service".to_string())
        );
        // The fake's unit stays "disabled", so the reported login state comes from systemd, not from the request.
        assert!(
            out.starts_with("agent login start: not enabled at login\n"),
            "{out}"
        );
        let r = FakeRunner::new("active", "enabled");
        let (res, out) = run(&r, &["disable"], false);
        // Still enabled afterwards (the fake never changes): reported as the package's global enable.
        assert!(res.unwrap_err().message.contains("--global disable"));
        assert!(out.is_empty());
    }

    /// A one-connection agent: answers the handshake, then `reply` (None: never answers) to the next request.
    fn fake_agent(reply: Option<Reply>) -> (tempfile::TempDir, std::path::PathBuf) {
        use keyloom_ipc::agent::{LineReader, PROTOCOL_VERSION, write_line};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("agent.sock");
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut writer = stream.try_clone().unwrap();
            let mut reader = LineReader::new(stream);
            let _: Option<Request> = reader.read_message().unwrap();
            let hello = Reply::Hello {
                version: PROTOCOL_VERSION,
                agent_version: "test".into(),
            };
            write_line(&mut writer, &hello).unwrap();
            let _: Option<Request> = reader.read_message().unwrap();
            match reply {
                Some(r) => write_line(&mut writer, &r).unwrap(),
                None => std::thread::sleep(Duration::from_secs(2)),
            }
        });
        (dir, path)
    }

    #[test]
    fn reload_wait_returns_the_agents_reload() {
        let (_dir, sock) = fake_agent(Some(Reply::Reloaded {
            generation: 7,
            snippet_count: 3,
        }));
        let (n, g, ms) = reload_and_wait_at(&sock, 5.0).unwrap();
        assert_eq!((n, g), (3, 7));
        assert!(ms >= 0.0);
    }

    #[test]
    fn reload_wait_times_out() {
        let (_dir, sock) = fake_agent(None);
        let e = reload_and_wait_at(&sock, 0.2).unwrap_err();
        assert_eq!(
            (e.code, e.message.as_str()),
            (ExitCode::Error, "agent did not reload within 0.2 s")
        );
    }

    #[test]
    fn no_agent_means_no_index() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(agent_index_at(&dir.path().join("missing.sock")), None);
        assert!(reload_and_wait_at(&dir.path().join("missing.sock"), 1.0).is_err());
    }

    #[test]
    fn published_status_needs_a_live_pid() {
        let st = |running, pid| AgentStatus {
            running,
            pid,
            ..Default::default()
        };
        assert_eq!(published_state_from(None, |_| true), AgentState::Stopped);
        assert!(published_state_from(Some(st(true, 7)), |_| true).is_running());
        assert!(!published_state_from(Some(st(true, 7)), |_| false).is_running());
        assert!(!published_state_from(Some(st(true, 0)), |_| true).is_running());
        assert!(!published_state_from(Some(st(true, -1)), |_| true).is_running());
        let denied = AgentStatus {
            input_monitoring_denied: true,
            ..Default::default()
        };
        assert_eq!(
            published_state_from(Some(denied), |_| true),
            AgentState::PermissionDenied
        );
        assert!(pid_alive(std::process::id() as i32));
    }
}
