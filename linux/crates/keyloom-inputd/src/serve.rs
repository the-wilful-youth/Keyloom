//! One authenticated agent connection: hello exchange, subscription, then `Type`/`Ping` requests until it closes.

use crate::hub::{Hub, Sink};
use keyloom_input::keys::validate_steps;
use keyloom_ipc::inputd::{Request, ServerMessage, Step, VERSION, read_message, write_message};
use std::io::{self, Write};
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// How long a client has to send its hello.
pub const HELLO_TIMEOUT: Duration = Duration::from_secs(5);
/// A stuck client loses its subscription after this long instead of stalling every other one.
pub const WRITE_TIMEOUT: Duration = Duration::from_secs(2);
/// Longest pause between typed steps (100 ms).
pub const MAX_DELAY_US: u32 = 100_000;
/// Longest a request may spend in pauses (1 s), because the active session is checked once per request: a request
/// can't keep typing into a session the user switched or locked away from.
pub const MAX_TOTAL_DELAY_US: u64 = 1_000_000;

/// Sends key steps through the virtual keyboard.
pub trait Typer: Send + Sync {
    fn type_steps(&self, steps: &[Step], delay: Duration) -> io::Result<()>;
}

/// The connection's write side, shared by the hub (events) and the request loop (replies). Each `write` sends a
/// whole frame under the lock, so frames from the two never interleave.
#[derive(Clone)]
pub struct SharedWriter(Arc<Mutex<UnixStream>>);

impl SharedWriter {
    pub fn new(stream: UnixStream) -> Self {
        SharedWriter(Arc::new(Mutex::new(stream)))
    }
}

impl Write for SharedWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut s = self.0.lock().unwrap_or_else(|e| e.into_inner());
        s.write_all(buf)?;
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Sink for SharedWriter {
    fn shutdown(&mut self) {
        let s = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let _ = s.shutdown(std::net::Shutdown::Both);
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Answers one request; None for a request that ends the connection.
fn reply(
    req: Request,
    uid: u32,
    hub: &Mutex<Hub<SharedWriter>>,
    typer: &dyn Typer,
) -> Option<ServerMessage> {
    Some(match req {
        Request::Hello { .. } => return None,
        Request::Ping => ServerMessage::Pong,
        Request::Type { steps, delay_us } => {
            if !lock(hub).is_active(uid) {
                // Another user's session (or a lock screen) has the keyboard: never type into it.
                ServerMessage::Error("session inactive".into())
            } else if delay_us > MAX_DELAY_US {
                ServerMessage::Error(format!("delay {delay_us} µs exceeds {MAX_DELAY_US} µs"))
            } else if steps.len() as u64 * delay_us as u64 > MAX_TOTAL_DELAY_US {
                ServerMessage::Error(format!(
                    "{} steps at {delay_us} µs exceed {MAX_TOTAL_DELAY_US} µs in total",
                    steps.len()
                ))
            } else if let Err(e) = validate_steps(&steps) {
                ServerMessage::Error(e)
            } else {
                match typer.type_steps(&steps, Duration::from_micros(delay_us as u64)) {
                    Ok(()) => ServerMessage::Typed,
                    Err(e) => ServerMessage::Error(format!("typing failed: {e}")),
                }
            }
        }
    })
}

/// Runs an authenticated connection to the end ([`HELLO_TIMEOUT`] for `hello_timeout` outside tests). The hello goes out first; a client with another protocol version, a
/// garbled frame or a second hello is disconnected.
pub fn serve(
    stream: UnixStream,
    uid: u32,
    id: u64,
    hub: &Mutex<Hub<SharedWriter>>,
    typer: &dyn Typer,
    hello_timeout: Duration,
) -> io::Result<()> {
    stream.set_read_timeout(Some(hello_timeout))?;
    stream.set_write_timeout(Some(WRITE_TIMEOUT))?;
    let mut reader = stream.try_clone()?;
    let mut writer = SharedWriter::new(stream);
    write_message(&mut writer, &ServerMessage::Hello { version: VERSION })?;
    match read_message::<Request>(&mut reader)? {
        Request::Hello { version } if version == VERSION => {}
        Request::Hello { version } => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("protocol version {version}, expected {VERSION}"),
            ));
        }
        _ => return Err(io::Error::new(io::ErrorKind::InvalidData, "no hello")),
    }
    reader.set_read_timeout(None)?;
    if !lock(hub).add(uid, id, writer.clone()) {
        return Err(io::ErrorKind::BrokenPipe.into());
    }
    let result = loop {
        let req = match read_message::<Request>(&mut reader) {
            Ok(r) => r,
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => break Ok(()),
            Err(e) => break Err(e),
        };
        let Some(answer) = reply(req, uid, hub, typer) else {
            break Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unexpected hello",
            ));
        };
        if let Err(e) = write_message(&mut writer, &answer) {
            break Err(e);
        }
    };
    lock(hub).remove(uid, id);
    writer.shutdown();
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use keyloom_ipc::inputd::{KeyValue, frame, write_frame};
    use std::thread;

    #[derive(Default)]
    struct FakeTyper {
        typed: Mutex<Vec<(Vec<Step>, Duration)>>,
        fail: bool,
    }

    impl Typer for FakeTyper {
        fn type_steps(&self, steps: &[Step], delay: Duration) -> io::Result<()> {
            if self.fail {
                return Err(io::Error::other("uinput gone"));
            }
            self.typed.lock().unwrap().push((steps.to_vec(), delay));
            Ok(())
        }
    }

    type Shared = Arc<Mutex<Hub<SharedWriter>>>;

    fn start(
        hub: &Shared,
        typer: Arc<FakeTyper>,
        uid: u32,
        id: u64,
    ) -> (UnixStream, thread::JoinHandle<io::Result<()>>) {
        let (server, client) = UnixStream::pair().unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let hub = hub.clone();
        let h = thread::spawn(move || serve(server, uid, id, &hub, &*typer, HELLO_TIMEOUT));
        (client, h)
    }

    fn recv(c: &mut UnixStream) -> ServerMessage {
        read_message(c).unwrap()
    }

    fn send(c: &mut UnixStream, r: &Request) {
        write_message(c, r).unwrap();
    }

    fn hello(c: &mut UnixStream) {
        assert_eq!(recv(c), ServerMessage::Hello { version: VERSION });
        send(c, &Request::Hello { version: VERSION });
    }

    #[test]
    fn full_session_ping_type_and_events() {
        let hub: Shared = Default::default();
        hub.lock().unwrap().set_active_uid(Some(1000));
        let typer = Arc::new(FakeTyper::default());
        let (mut c, h) = start(&hub, typer.clone(), 1000, 1);
        hello(&mut c);
        assert_eq!(recv(&mut c), ServerMessage::Active);
        send(&mut c, &Request::Ping);
        assert_eq!(recv(&mut c), ServerMessage::Pong);
        let steps = vec![
            Step {
                code: 30,
                down: true,
            },
            Step {
                code: 30,
                down: false,
            },
        ];
        send(
            &mut c,
            &Request::Type {
                steps: steps.clone(),
                delay_us: 500,
            },
        );
        assert_eq!(recv(&mut c), ServerMessage::Typed);
        assert_eq!(
            *typer.typed.lock().unwrap(),
            [(steps, Duration::from_micros(500))]
        );
        hub.lock().unwrap().key(44, KeyValue::Repeat, 7);
        assert_eq!(
            recv(&mut c),
            ServerMessage::Key {
                code: 44,
                value: KeyValue::Repeat,
                device: 7
            }
        );
        drop(c);
        h.join().unwrap().unwrap();
        assert_eq!(hub.lock().unwrap().subscriber_count(), 0);
    }

    #[test]
    fn typing_is_refused_while_inactive_and_for_bad_requests() {
        let hub: Shared = Default::default();
        let typer = Arc::new(FakeTyper::default());
        let (mut c, _h) = start(&hub, typer.clone(), 1000, 1);
        hello(&mut c);
        assert_eq!(recv(&mut c), ServerMessage::Inactive);
        let steps = vec![Step {
            code: 30,
            down: true,
        }];
        send(
            &mut c,
            &Request::Type {
                steps: steps.clone(),
                delay_us: 0,
            },
        );
        assert_eq!(
            recv(&mut c),
            ServerMessage::Error("session inactive".into())
        );
        hub.lock().unwrap().set_active_uid(Some(1000));
        assert_eq!(recv(&mut c), ServerMessage::Active);
        send(
            &mut c,
            &Request::Type {
                steps: steps.clone(),
                delay_us: MAX_DELAY_US + 1,
            },
        );
        assert!(matches!(recv(&mut c), ServerMessage::Error(e) if e.contains("delay")));
        // Each pause is allowed, but together they would outlast one session check.
        send(
            &mut c,
            &Request::Type {
                steps: vec![steps[0]; 11],
                delay_us: MAX_DELAY_US,
            },
        );
        assert!(matches!(recv(&mut c), ServerMessage::Error(e) if e.contains("in total")));
        send(
            &mut c,
            &Request::Type {
                steps: vec![Step {
                    code: 0x110,
                    down: true,
                }],
                delay_us: 0,
            },
        );
        assert_eq!(
            recv(&mut c),
            ServerMessage::Error("key code 272 is not typeable".into())
        );
        assert!(typer.typed.lock().unwrap().is_empty());
    }

    #[test]
    fn typing_failures_are_reported() {
        let hub: Shared = Default::default();
        hub.lock().unwrap().set_active_uid(Some(5));
        let typer = Arc::new(FakeTyper {
            fail: true,
            ..Default::default()
        });
        let (mut c, _h) = start(&hub, typer, 5, 1);
        hello(&mut c);
        recv(&mut c);
        send(
            &mut c,
            &Request::Type {
                steps: vec![Step {
                    code: 30,
                    down: true,
                }],
                delay_us: 0,
            },
        );
        assert_eq!(
            recv(&mut c),
            ServerMessage::Error("typing failed: uinput gone".into())
        );
    }

    #[test]
    fn version_mismatch_garbage_and_second_hello_disconnect() {
        let hub: Shared = Default::default();
        let typer = Arc::new(FakeTyper::default());

        let (mut c, h) = start(&hub, typer.clone(), 1, 1);
        assert_eq!(recv(&mut c), ServerMessage::Hello { version: VERSION });
        send(
            &mut c,
            &Request::Hello {
                version: VERSION + 1,
            },
        );
        assert!(h.join().unwrap().is_err());
        assert_eq!(hub.lock().unwrap().subscriber_count(), 0);

        let (mut c, h) = start(&hub, typer.clone(), 1, 2);
        recv(&mut c);
        send(&mut c, &Request::Ping); // no hello first
        assert!(h.join().unwrap().is_err());

        let (mut c, h) = start(&hub, typer.clone(), 1, 3);
        hello(&mut c);
        recv(&mut c);
        write_frame(&mut c, &[0x30, 0, 0]).unwrap(); // truncated Type
        assert!(h.join().unwrap().is_err());
        assert_eq!(hub.lock().unwrap().subscriber_count(), 0);

        let (mut c, h) = start(&hub, typer, 1, 4);
        hello(&mut c);
        recv(&mut c);
        c.write_all(&frame(&Request::Hello { version: VERSION }).unwrap())
            .unwrap();
        assert!(h.join().unwrap().is_err());
    }

    #[test]
    fn silent_clients_time_out_during_hello() {
        let hub: Shared = Default::default();
        let (server, _client) = UnixStream::pair().unwrap();
        let start = std::time::Instant::now();
        let wait = Duration::from_millis(200);
        let r = serve(server, 1, 1, &hub, &FakeTyper::default(), wait);
        assert!(r.is_err());
        assert!(start.elapsed() >= wait);
        assert_eq!(hub.lock().unwrap().subscriber_count(), 0);
    }

    #[test]
    fn a_second_connection_of_the_same_user_replaces_the_first() {
        let hub: Shared = Default::default();
        hub.lock().unwrap().set_active_uid(Some(1000));
        let typer = Arc::new(FakeTyper::default());
        let (mut first, h1) = start(&hub, typer.clone(), 1000, 1);
        hello(&mut first);
        recv(&mut first);
        let (mut second, _h2) = start(&hub, typer, 1000, 2);
        hello(&mut second);
        assert_eq!(recv(&mut second), ServerMessage::Active);
        // The first one is shut down by the hub; its loop ends.
        h1.join().unwrap().ok();
        assert!(read_message::<ServerMessage>(&mut first).is_err());
        hub.lock().unwrap().key(30, KeyValue::Down, 0);
        assert!(matches!(
            recv(&mut second),
            ServerMessage::Key { code: 30, .. }
        ));
        assert_eq!(hub.lock().unwrap().subscriber_count(), 1);
    }
}
