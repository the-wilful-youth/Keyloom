//! Running `systemctl` with a deadline (port of `AgentService.run`). Injected through `CommandRunner` so tests never
//! touch the real user manager.

use std::io::Read;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

/// The status `run` returns when the tool did not finish in time (it was killed). Callers treat it as failure.
pub const TIMED_OUT: i32 = -2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandOutput {
    /// Exit status; a signal number if killed by a signal, -1 if it couldn't be run, `TIMED_OUT` on timeout.
    pub status: i32,
    /// stdout and stderr together.
    pub output: String,
}

impl CommandOutput {
    pub fn new(status: i32, output: impl Into<String>) -> Self {
        CommandOutput {
            status,
            output: output.into(),
        }
    }

    pub fn succeeded(&self) -> bool {
        self.status == 0
    }

    pub fn timed_out(&self) -> bool {
        self.status == TIMED_OUT
    }
}

/// Runs a tool and returns its status and output, bounded by `timeout`.
pub trait CommandRunner {
    fn run(&self, program: &str, args: &[&str], timeout: Duration) -> CommandOutput;
}

impl<T: CommandRunner + ?Sized> CommandRunner for &T {
    fn run(&self, program: &str, args: &[&str], timeout: Duration) -> CommandOutput {
        (**self).run(program, args, timeout)
    }
}

/// The real runner (`run`).
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemRunner;

impl CommandRunner for SystemRunner {
    fn run(&self, program: &str, args: &[&str], timeout: Duration) -> CommandOutput {
        run(program, args, timeout)
    }
}

/// Runs a tool with a deadline: a hung tool is killed and reported as `TIMED_OUT`, so a reconcile can't block forever.
/// Output is read while it runs (a full pipe can't stall it) into a locked buffer that is only snapshotted. After the
/// tool exits, EOF is awaited for at most 1 s: a grandchild holding the pipe open delays nothing (its reader thread
/// ends when the grandchild closes the pipe).
pub fn run(program: &str, args: &[&str], timeout: Duration) -> CommandOutput {
    let spawned = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let Ok(mut child) = spawned else {
        return CommandOutput::new(-1, format!("cannot run {program}"));
    };
    let buffer = Arc::new(Mutex::new(Vec::new()));
    let (eof, eof_seen) = mpsc::channel();
    let pipes: [Option<Box<dyn Read + Send>>; 2] = [
        child
            .stdout
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
        child
            .stderr
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    ];
    for mut pipe in pipes.into_iter().flatten() {
        let (buffer, eof) = (Arc::clone(&buffer), eof.clone());
        thread::spawn(move || {
            let mut chunk = [0u8; 8192];
            while let Ok(n @ 1..) = pipe.read(&mut chunk) {
                if let Ok(mut b) = buffer.lock() {
                    b.extend_from_slice(&chunk[..n]);
                }
            }
            let _ = eof.send(());
        });
    }
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
            _ => break None,
        }
    };
    let Some(status) = status else {
        let _ = child.kill();
        wait_briefly(&mut child, Duration::from_secs(1));
        let name = Path::new(program)
            .file_name()
            .map_or(program.into(), |n| n.to_string_lossy());
        let verb = args.iter().find(|a| !a.starts_with('-')).unwrap_or(&"");
        return CommandOutput::new(
            TIMED_OUT,
            format!("{name} {verb} timed out after {} s", timeout.as_secs()),
        );
    };
    let eof_deadline = Instant::now() + Duration::from_secs(1);
    for _ in 0..2 {
        let left = eof_deadline.saturating_duration_since(Instant::now());
        if eof_seen.recv_timeout(left).is_err() {
            break;
        }
    }
    let data = buffer.lock().map(|b| b.clone()).unwrap_or_default();
    let code = status.code().or(status.signal()).unwrap_or(-1);
    CommandOutput::new(code, String::from_utf8_lossy(&data))
}

fn wait_briefly(child: &mut Child, limit: Duration) {
    let end = Instant::now() + limit;
    while Instant::now() < end {
        if !matches!(child.try_wait(), Ok(None)) {
            return;
        }
        thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hung_tool_is_killed_and_reported_as_timed_out() {
        let began = Instant::now();
        let r = run("/bin/sleep", &["30"], Duration::from_millis(300));
        assert!(r.timed_out() && r.output.contains("timed out"), "{r:?}");
        assert!(began.elapsed() < Duration::from_secs(5));
        assert_eq!(
            run("/bin/echo", &["hi"], Duration::from_secs(5)),
            CommandOutput::new(0, "hi\n")
        );
    }

    #[test]
    fn returns_large_output_without_pipe_deadlock() {
        let r = run(
            "/bin/sh",
            &["-c", "head -c 200000 /dev/zero | tr '\\0' a"],
            Duration::from_secs(5),
        );
        assert_eq!(r.status, 0);
        assert_eq!(r.output.len(), 200_000);
    }

    #[test]
    fn times_out_when_a_grandchild_keeps_the_pipe_open() {
        let began = Instant::now();
        let r = run(
            "/bin/sh",
            &["-c", "sleep 5 & exec sleep 30"],
            Duration::from_secs(1),
        );
        assert!(r.timed_out());
        assert!(began.elapsed() < Duration::from_secs(4));
    }

    #[test]
    fn returns_after_exit_even_if_a_grandchild_keeps_the_pipe_open() {
        let began = Instant::now();
        let r = run(
            "/bin/sh",
            &["-c", "sleep 5 & echo hi"],
            Duration::from_secs(5),
        );
        assert_eq!(r, CommandOutput::new(0, "hi\n"));
        assert!(began.elapsed() < Duration::from_secs(4));
    }

    #[test]
    fn merges_stderr_and_reports_exit_codes_and_missing_tools() {
        let r = run(
            "/bin/sh",
            &["-c", "echo oops >&2; exit 3"],
            Duration::from_secs(5),
        );
        assert_eq!(r, CommandOutput::new(3, "oops\n"));
        assert_eq!(
            run("/nonexistent/tool", &[], Duration::from_secs(1)).status,
            -1
        );
    }
}
