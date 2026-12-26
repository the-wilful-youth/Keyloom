//! The keyloom-inputd connection: hello exchange, then key events into the agent's queue; `Type` requests go out
//! through [`Link`]. Reconnects with `TapReenableBackoff` (immediate, then 100 ms doubling up to 5 s while drops keep
//! coming), so an absent or refusing inputd costs one attempt every few seconds and never spins.
//!
//! Which failures are transient: a dropped connection, `ECONNREFUSED` (the socket file is there but inputd is
//! restarting), timeouts, a protocol-version mismatch (an upgrade in progress: the package restarts both sides), and a
//! refusal while this user's session isn't the active, unlocked seat0 session (inputd refuses those by design; the
//! agent waits for its turn). Permanent: the socket is missing (inputd not installed or stopped), or inputd refuses
//! the agent although its session is active (not the installed setgid agent). Permanent failures are retried for
//! [`GIVE_UP_AFTER`] (an inputd restart removes its socket briefly), then the agent exits with [`EXIT_NO_INPUTD`].

use crate::core::{Event, InputdLink};
use keyloom_core::TapReenableBackoff;
use keyloom_ipc::inputd::{Request, ServerMessage, VERSION, read_message, write_message};
use std::io;
use std::os::unix::net::UnixStream;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long inputd has to send its hello (it authenticates first).
pub const HELLO_TIMEOUT: Duration = Duration::from_secs(5);
/// A stuck inputd can't block the agent's thread longer than this per request.
pub const WRITE_TIMEOUT: Duration = Duration::from_secs(2);
/// EX_NOPERM: inputd is missing or refuses this agent. The user unit has `RestartPreventExitStatus=77`, so systemd
/// doesn't restart into the same refusal (78, EX_CONFIG, stays the test-isolation refusal).
pub const EXIT_NO_INPUTD: i32 = 77;
/// How long a permanent-looking failure must last, without a connection in between, before the agent gives up.
pub const GIVE_UP_AFTER: Duration = Duration::from_secs(30);

/// How a failed connection attempt (or a dropped connection) counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    Transient,
    /// No socket at the path: inputd isn't installed or isn't running.
    Missing,
    /// inputd closed before its hello, or the socket isn't accessible: refused.
    Refused,
}

pub fn classify(e: &io::Error) -> Failure {
    match e.kind() {
        io::ErrorKind::NotFound => Failure::Missing,
        io::ErrorKind::PermissionDenied => Failure::Refused,
        _ => Failure::Transient,
    }
}

/// When to stop retrying. `session_active` says whether this user owns the active, unlocked seat0 session (logind):
/// only then is a refusal about the agent itself.
pub struct GiveUp {
    pub after: Duration,
    pub session_active: Box<dyn FnMut() -> bool + Send>,
}

type Shared = Arc<Mutex<Option<UnixStream>>>;

/// The write side, shared with the reader thread, which sets it on every (re)connect.
#[derive(Clone, Default)]
pub struct Link(Shared);

impl InputdLink for Link {
    fn send(&self, request: &Request) -> io::Result<()> {
        let mut guard = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let stream = guard.as_mut().ok_or(io::ErrorKind::NotConnected)?;
        write_message(stream, request)
    }
}

pub type Connect = Box<dyn FnMut() -> io::Result<UnixStream> + Send>;

/// Starts the reader thread. It ends when the agent's queue is gone, or after sending [`Event::InputdGaveUp`].
pub fn spawn(
    mut connect: Connect,
    link: Link,
    tx: Sender<Event>,
    mut give_up: GiveUp,
) -> io::Result<()> {
    std::thread::Builder::new()
        .name("inputd".into())
        .spawn(move || {
            let mut backoff = TapReenableBackoff::new();
            let start = Instant::now();
            let mut last_error = String::new();
            let mut failing_since: Option<Instant> = None;
            loop {
                let mut connected = false;
                let e = session(&mut connect, &link, &tx, &mut connected);
                *link.0.lock().unwrap_or_else(|e| e.into_inner()) = None;
                let Err(e) = e else { return }; // the agent is gone
                if tx.send(Event::InputdDisconnected).is_err() {
                    return;
                }
                let permanent = !connected
                    && match classify(&e) {
                        Failure::Transient => false,
                        Failure::Missing => true,
                        Failure::Refused => (give_up.session_active)(),
                    };
                if !permanent {
                    failing_since = None;
                } else if failing_since.get_or_insert_with(Instant::now).elapsed() >= give_up.after
                {
                    let _ = tx.send(Event::InputdGaveUp(e.to_string()));
                    return;
                }
                let text = e.to_string();
                if text != last_error {
                    log::warn!("keyloom-inputd: {text}; retrying");
                    last_error = text;
                }
                let delay = backoff.delay(start.elapsed().as_nanos() as u64);
                std::thread::sleep(Duration::from_nanos(delay));
            }
        })?;
    Ok(())
}

/// One connection, to its end. Ok only when the agent's queue is gone.
fn session(
    connect: &mut Connect,
    link: &Link,
    tx: &Sender<Event>,
    connected: &mut bool,
) -> io::Result<()> {
    let stream = connect()?;
    stream.set_read_timeout(Some(HELLO_TIMEOUT))?;
    stream.set_write_timeout(Some(WRITE_TIMEOUT))?;
    let mut reader = stream.try_clone()?;
    // inputd closes without a hello when it refuses us (not the setgid agent, or not the active session).
    match read_message::<ServerMessage>(&mut reader) {
        Ok(ServerMessage::Hello { version }) if version == VERSION => {}
        Ok(ServerMessage::Hello { version }) => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("protocol version {version}, expected {VERSION}"),
            ));
        }
        Ok(_) => return Err(io::Error::new(io::ErrorKind::InvalidData, "no hello")),
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "connection refused (is this the installed agent, in the active session?)",
            ));
        }
        Err(e) => return Err(e),
    }
    let mut writer = stream.try_clone()?;
    write_message(&mut writer, &Request::Hello { version: VERSION })?;
    reader.set_read_timeout(None)?;
    *link.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(writer);
    *connected = true;
    if tx.send(Event::InputdConnected).is_err() {
        return Ok(());
    }
    loop {
        let m = read_message::<ServerMessage>(&mut reader)?;
        if tx.send(Event::Inputd(m)).is_err() {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;
    use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};

    fn start(path: std::path::PathBuf, after: Duration, active: bool) -> Receiver<Event> {
        let (tx, rx) = channel();
        let connect: Connect = Box::new(move || UnixStream::connect(&path));
        let give_up = GiveUp {
            after,
            session_active: Box::new(move || active),
        };
        spawn(connect, Link::default(), tx, give_up).unwrap();
        rx
    }

    /// The give-up reason, or None if the client is still retrying after `attempts` disconnects.
    fn gave_up(rx: &Receiver<Event>, attempts: usize) -> Option<String> {
        let mut seen = 0;
        loop {
            match rx.recv_timeout(Duration::from_secs(10)) {
                Ok(Event::InputdGaveUp(reason)) => return Some(reason),
                Ok(Event::InputdDisconnected) => {
                    seen += 1;
                    if seen > attempts {
                        return None;
                    }
                }
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout) => panic!("no event"),
                Err(RecvTimeoutError::Disconnected) => panic!("client thread ended"),
            }
        }
    }

    #[test]
    fn failures_are_classified() {
        let e = |k| io::Error::from(k);
        assert_eq!(classify(&e(io::ErrorKind::NotFound)), Failure::Missing);
        assert_eq!(
            classify(&e(io::ErrorKind::PermissionDenied)),
            Failure::Refused
        );
        for k in [
            io::ErrorKind::ConnectionRefused,
            io::ErrorKind::UnexpectedEof,
            io::ErrorKind::ConnectionReset,
            io::ErrorKind::TimedOut,
            io::ErrorKind::WouldBlock,
            io::ErrorKind::InvalidData,
        ] {
            assert_eq!(classify(&e(k)), Failure::Transient, "{k:?}");
        }
    }

    #[test]
    fn a_missing_socket_gives_up_after_the_grace_period_only() {
        let dir = tempfile::tempdir().unwrap();
        let rx = start(dir.path().join("inputd.sock"), Duration::ZERO, false);
        assert!(gave_up(&rx, 3).is_some());
        // With a grace period, the first attempts keep retrying (an inputd restart removes the socket briefly).
        let rx = start(
            dir.path().join("inputd.sock"),
            Duration::from_secs(60),
            false,
        );
        assert_eq!(gave_up(&rx, 2), None);
    }

    /// inputd's refusal: accept, then close without a hello.
    fn refusing_server(path: &std::path::Path) {
        let listener = UnixListener::bind(path).unwrap();
        std::thread::spawn(move || {
            for c in listener.incoming() {
                drop(c);
            }
        });
    }

    #[test]
    fn a_refusal_is_permanent_only_while_the_session_is_active() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("inputd.sock");
        refusing_server(&path);
        let reason = gave_up(&start(path.clone(), Duration::ZERO, true), 3).unwrap();
        assert!(reason.contains("refused"), "{reason}");
        // Another user's turn on seat0, or a locked screen: wait.
        assert_eq!(gave_up(&start(path, Duration::ZERO, false), 2), None);
    }

    #[test]
    fn a_socket_nobody_listens_on_is_transient() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("inputd.sock");
        drop(UnixListener::bind(&path).unwrap()); // the file stays: ECONNREFUSED
        assert_eq!(gave_up(&start(path, Duration::ZERO, true), 2), None);
    }
}
