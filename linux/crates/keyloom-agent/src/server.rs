//! The agent socket (`Paths::agent_socket()`, 0600 in the 0700 runtime directory) for keyloom-app and the CLI:
//! newline-delimited JSON (`keyloom_ipc::agent`). Every connection is checked first (the peer's uid must be ours), at
//! most `MAX_CONNECTIONS` at a time. Each request is answered by the agent's thread, where the state lives.

use crate::core::Event;
use keyloom_ipc::agent::{
    FORM_SUBMIT_TIMEOUT, LineReader, MAX_CONNECTIONS, PROTOCOL_VERSION, RELOAD_TIMEOUT,
    REQUEST_TIMEOUT, Reply, Request, decode_line, encode_line,
};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};

/// Who may connect (`keyloom_ipc::agent::check_peer` in production).
pub type Authorize = fn(&UnixStream) -> io::Result<()>;

/// Creates the runtime directory (0700) and binds the socket (0600). A stale socket file is replaced: the caller holds
/// the agent's single-instance lock, so no other agent owns it.
pub fn bind(socket: &Path) -> io::Result<UnixListener> {
    if let Some(dir) = socket.parent() {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    match std::fs::symlink_metadata(socket) {
        Ok(m) if m.file_type().is_socket() => std::fs::remove_file(socket)?,
        Ok(_) => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("{} exists and is not a socket", socket.display()),
            ));
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let listener = UnixListener::bind(socket)?;
    std::fs::set_permissions(socket, std::fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}

/// Accepts connections on a thread of its own.
pub fn spawn(
    listener: UnixListener,
    tx: Sender<Event>,
    authorize: Authorize,
    agent_version: String,
) -> io::Result<()> {
    std::thread::Builder::new()
        .name("agent-socket".into())
        .spawn(move || {
            let active = Arc::new(AtomicUsize::new(0));
            let ids = AtomicU64::new(1);
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                if let Err(e) = authorize(&stream) {
                    log::warn!("agent socket: connection refused: {e}");
                    continue;
                }
                if active.load(Ordering::SeqCst) >= MAX_CONNECTIONS {
                    log::warn!("agent socket: too many connections; one refused");
                    continue;
                }
                active.fetch_add(1, Ordering::SeqCst);
                let id = ids.fetch_add(1, Ordering::Relaxed);
                let (tx, active, version) = (tx.clone(), active.clone(), agent_version.clone());
                let spawned = std::thread::Builder::new()
                    .name(format!("client{id}"))
                    .spawn(move || {
                        serve(stream, id, &tx, &version);
                        let _ = tx.send(Event::Unsubscribe { conn: id });
                        active.fetch_sub(1, Ordering::SeqCst);
                    });
                if spawned.is_err() {
                    log::warn!("agent socket: can't serve connection {id}");
                }
            }
        })?;
    Ok(())
}

fn write_reply(writer: &Mutex<UnixStream>, reply: &Reply) -> io::Result<()> {
    let line = encode_line(reply)?;
    let mut w = writer.lock().unwrap_or_else(|e| e.into_inner());
    w.write_all(&line)
}

/// One connection, until it closes or sends an oversized line.
pub fn serve(stream: UnixStream, id: u64, tx: &Sender<Event>, agent_version: &str) {
    let _ = stream.set_write_timeout(Some(REQUEST_TIMEOUT));
    let Ok(clone) = stream.try_clone() else {
        return;
    };
    let writer = Arc::new(Mutex::new(clone));
    let mut reader = LineReader::new(stream);
    loop {
        let request = match reader.read_line() {
            Ok(None) | Err(_) => return,
            Ok(Some(line)) => decode_line::<Request>(line),
        };
        let reply = match request {
            Err(_) => Reply::Error {
                message: "invalid request".into(), // never echo the line: it may carry form values
            },
            Ok(Request::Hello { .. }) => Reply::Hello {
                version: PROTOCOL_VERSION,
                agent_version: agent_version.into(),
            },
            Ok(Request::Subscribe) => {
                // The reply goes out first, so every event (status, a waiting form) follows it on the wire.
                if write_reply(&writer, &Reply::Ok).is_err() {
                    return;
                }
                let w = writer.clone();
                let sink = Box::new(move |r: &Reply| write_reply(&w, r));
                if tx.send(Event::Subscribe { conn: id, sink }).is_err() {
                    return;
                }
                continue;
            }
            Ok(request) => {
                let timeout = match request {
                    Request::SubmitForm { .. } => FORM_SUBMIT_TIMEOUT,
                    Request::Reload => RELOAD_TIMEOUT,
                    _ => REQUEST_TIMEOUT,
                };
                let (reply, answer) = mpsc::channel();
                if tx.send(Event::Command { request, reply }).is_err() {
                    return;
                }
                answer
                    .recv_timeout(timeout)
                    .unwrap_or_else(|_| Reply::Error {
                        message: "the agent didn't answer in time".into(),
                    })
            }
        };
        if write_reply(&writer, &reply).is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::time::Duration;

    fn short_dir() -> tempfile::TempDir {
        // Socket paths are limited to ~100 bytes; the platform temp dir can be longer.
        tempfile::tempdir_in("/tmp").unwrap()
    }

    fn closed(mut s: UnixStream) -> bool {
        let _ = s.set_read_timeout(Some(Duration::from_secs(5))); // EINVAL on macOS once closed
        let mut b = [0u8; 1];
        matches!(s.read(&mut b), Ok(0) | Err(_))
    }

    #[test]
    fn bind_is_private_and_replaces_only_stale_sockets() {
        let dir = short_dir();
        let socket = dir.path().join("run/agent.sock");
        let first = bind(&socket).unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&socket), 0o600);
        assert_eq!(mode(socket.parent().unwrap()), 0o700);
        drop(first);
        bind(&socket).unwrap(); // stale socket replaced
        let file = dir.path().join("run/not-a-socket");
        std::fs::write(&file, b"x").unwrap();
        assert!(bind(&file).is_err());
        assert_eq!(std::fs::read(&file).unwrap(), b"x");
    }

    #[test]
    fn refused_peers_and_extra_connections_are_closed() {
        let dir = short_dir();
        let socket = dir.path().join("a.sock");
        let (tx, _rx) = mpsc::channel();
        spawn(
            bind(&socket).unwrap(),
            tx,
            |_| Err(io::ErrorKind::PermissionDenied.into()),
            "t".into(),
        )
        .unwrap();
        assert!(closed(UnixStream::connect(&socket).unwrap()));

        let socket = dir.path().join("b.sock");
        let (tx, _rx) = mpsc::channel();
        spawn(bind(&socket).unwrap(), tx, |_| Ok(()), "t".into()).unwrap();
        let mut held = Vec::new();
        for _ in 0..MAX_CONNECTIONS {
            let mut c =
                keyloom_ipc::agent::AgentClient::handshake(UnixStream::connect(&socket).unwrap());
            assert!(c.as_mut().is_ok());
            held.push(c);
        }
        assert!(closed(UnixStream::connect(&socket).unwrap()));
        drop(held);
        // Slots free up again once clients leave.
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            let s = UnixStream::connect(&socket).unwrap();
            if keyloom_ipc::agent::AgentClient::handshake(s).is_ok() {
                break;
            }
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}
