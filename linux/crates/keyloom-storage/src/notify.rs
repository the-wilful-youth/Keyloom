//! "Snippets changed" notification from writers to the agent (port of `ChangeNotification.swift`).
//!
//! macOS posts a Darwin notification; Linux has no equivalent bus that every process shares, so writers send one
//! line of JSON, `{"type":"reload"}`, to the agent's socket (`Paths::agent_socket()`). The agent also watches the
//! database directory with inotify, so a lost notification only delays a reload. It carries no data: a spoofed
//! message only makes the agent re-read the owner-only database. Best effort, bounded wait, never fails the write.

use std::io::Write;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

pub struct ChangeNotification;

impl ChangeNotification {
    /// The message sent after a successful commit.
    pub const RELOAD_MESSAGE: &'static str = "{\"type\":\"reload\"}\n";
    /// The longest a writer waits for the agent to accept the message.
    pub const TIMEOUT: Duration = Duration::from_millis(250);

    /// Posted by writers after a successful commit.
    pub fn post() {
        Self::post_to(&keyloom_core::Paths::resolve().agent_socket());
    }

    /// Sends the reload line to `socket`; returns whether it was delivered within `TIMEOUT`. Connecting to a Unix
    /// socket whose backlog is full blocks, so the attempt runs on a helper thread and is abandoned after the timeout.
    pub fn post_to(socket: &Path) -> bool {
        let socket: PathBuf = socket.to_path_buf();
        let (tx, rx) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("keyloom-notify".into())
            .spawn(move || {
                let ok = (|| -> std::io::Result<()> {
                    let mut s = UnixStream::connect(&socket)?;
                    s.set_write_timeout(Some(Self::TIMEOUT))?;
                    s.write_all(Self::RELOAD_MESSAGE.as_bytes())?;
                    s.flush()
                })()
                .is_ok();
                let _ = tx.send(ok);
            });
        if spawned.is_err() {
            return false;
        }
        rx.recv_timeout(Self::TIMEOUT).unwrap_or(false)
    }
}
