//! Fan-out of keyboard events to authenticated agents: one subscriber per uid (a new connection replaces the old
//! one), key events only to the owner of the active seat0 session, dropped (never queued) while nobody qualifies.

use keyloom_ipc::inputd::{KeyValue, ServerMessage, write_message};
use std::collections::HashMap;
use std::io::Write;

/// A subscriber's outgoing side.
pub trait Sink: Write {
    /// Closes the connection, so its reader thread ends too. Called when the subscriber is replaced or fails.
    fn shutdown(&mut self) {}
}

struct Subscriber<W> {
    id: u64,
    sink: W,
    active: bool,
}

pub struct Hub<W: Sink> {
    subscribers: HashMap<u32, Subscriber<W>>,
    active_uid: Option<u32>,
    /// Key events forwarded and dropped since start (counts only; logged, never the keys).
    pub forwarded: u64,
    pub dropped: u64,
}

impl<W: Sink> Default for Hub<W> {
    fn default() -> Self {
        Hub {
            subscribers: HashMap::new(),
            active_uid: None,
            forwarded: 0,
            dropped: 0,
        }
    }
}

impl<W: Sink> Hub<W> {
    /// Owner of the active, unlocked seat0 session.
    pub fn active_uid(&self) -> Option<u32> {
        self.active_uid
    }

    pub fn is_active(&self, uid: u32) -> bool {
        self.active_uid == Some(uid)
    }

    pub fn subscriber_count(&self) -> usize {
        self.subscribers.len()
    }

    /// Registers connection `id` of `uid` and tells it whether it is active. An older connection of the same uid is
    /// closed. Returns false if the initial write failed (the connection is not kept).
    pub fn add(&mut self, uid: u32, id: u64, sink: W) -> bool {
        let active = self.is_active(uid);
        let mut sub = Subscriber { id, sink, active };
        if let Some(mut old) = self.subscribers.remove(&uid) {
            old.sink.shutdown();
        }
        let first = if active {
            ServerMessage::Active
        } else {
            ServerMessage::Inactive
        };
        if write_message(&mut sub.sink, &first).is_err() {
            sub.sink.shutdown();
            return false;
        }
        self.subscribers.insert(uid, sub);
        true
    }

    /// Removes connection `id` of `uid`, unless it was already replaced by a newer one.
    pub fn remove(&mut self, uid: u32, id: u64) {
        if self.subscribers.get(&uid).is_some_and(|s| s.id == id) {
            self.subscribers.remove(&uid);
        }
    }

    /// Session switch, lock or unlock: sends `Active`/`Inactive` to every subscriber whose state changed.
    pub fn set_active_uid(&mut self, uid: Option<u32>) {
        self.active_uid = uid;
        let mut failed = Vec::new();
        for (&u, sub) in &mut self.subscribers {
            let now = uid == Some(u);
            if now != sub.active {
                sub.active = now;
                let m = if now {
                    ServerMessage::Active
                } else {
                    ServerMessage::Inactive
                };
                if write_message(&mut sub.sink, &m).is_err() {
                    failed.push(u);
                }
            }
        }
        self.drop_failed(failed);
    }

    /// A key event from keyboard `device`: to the active user's agent, or dropped.
    pub fn key(&mut self, code: u16, value: KeyValue, device: u16) {
        let Some(uid) = self.active_uid.filter(|u| self.subscribers.contains_key(u)) else {
            self.dropped += 1;
            return;
        };
        let sub = self.subscribers.get_mut(&uid).expect("checked above");
        let m = ServerMessage::Key {
            code,
            value,
            device,
        };
        if write_message(&mut sub.sink, &m).is_ok() {
            self.forwarded += 1;
        } else {
            self.dropped += 1;
            self.drop_failed(vec![uid]);
        }
    }

    /// A keyboard was added or removed: every subscriber resets per-device state.
    pub fn devices_changed(&mut self) {
        let mut failed = Vec::new();
        for (&u, s) in &mut self.subscribers {
            if write_message(&mut s.sink, &ServerMessage::DevicesChanged).is_err() {
                failed.push(u);
            }
        }
        self.drop_failed(failed);
    }

    fn drop_failed(&mut self, uids: Vec<u32>) {
        for u in uids {
            if let Some(mut s) = self.subscribers.remove(&u) {
                s.sink.shutdown();
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use keyloom_ipc::inputd::read_message;
    use std::io::{self, Cursor};
    use std::sync::{Arc, Mutex};

    /// Records frames; `fail` makes writes fail.
    #[derive(Clone, Default)]
    pub struct Recorder {
        pub buf: Arc<Mutex<Vec<u8>>>,
        pub fail: Arc<Mutex<bool>>,
        pub closed: Arc<Mutex<bool>>,
    }

    impl Write for Recorder {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            if *self.fail.lock().unwrap() {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            self.buf.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Sink for Recorder {
        fn shutdown(&mut self) {
            *self.closed.lock().unwrap() = true;
        }
    }

    impl Recorder {
        pub fn messages(&self) -> Vec<ServerMessage> {
            let bytes = std::mem::take(&mut *self.buf.lock().unwrap());
            let mut c = Cursor::new(bytes);
            let mut v = Vec::new();
            while let Ok(m) = read_message(&mut c) {
                v.push(m);
            }
            v
        }
    }

    fn key(code: u16) -> ServerMessage {
        ServerMessage::Key {
            code,
            value: KeyValue::Down,
            device: 3,
        }
    }

    #[test]
    fn keys_go_only_to_the_active_user() {
        let mut hub = Hub::default();
        let (a, b) = (Recorder::default(), Recorder::default());
        hub.set_active_uid(Some(1000));
        assert!(hub.add(1000, 1, a.clone()));
        assert!(hub.add(1001, 2, b.clone()));
        hub.key(30, KeyValue::Down, 3);
        assert_eq!(a.messages(), [ServerMessage::Active, key(30)]);
        assert_eq!(b.messages(), [ServerMessage::Inactive]);
        assert_eq!((hub.forwarded, hub.dropped), (1, 0));

        // Fast user switch: 1001 becomes active, 1000 inactive, keys follow.
        hub.set_active_uid(Some(1001));
        hub.key(31, KeyValue::Down, 3);
        assert_eq!(a.messages(), [ServerMessage::Inactive]);
        assert_eq!(b.messages(), [ServerMessage::Active, key(31)]);

        // Lock screen / greeter: nobody active, keys dropped, not queued.
        hub.set_active_uid(None);
        hub.key(32, KeyValue::Down, 3);
        hub.set_active_uid(Some(1001));
        assert_eq!(
            b.messages(),
            [ServerMessage::Inactive, ServerMessage::Active]
        );
        assert_eq!(hub.dropped, 1);
        // No change, no message.
        hub.set_active_uid(Some(1001));
        assert_eq!(b.messages(), []);
    }

    #[test]
    fn keys_without_a_subscriber_are_dropped() {
        let mut hub: Hub<Recorder> = Hub::default();
        hub.set_active_uid(Some(1000));
        hub.key(30, KeyValue::Down, 0);
        assert_eq!(hub.dropped, 1);
    }

    #[test]
    fn a_new_connection_replaces_the_old_one_of_the_same_uid() {
        let mut hub = Hub::default();
        hub.set_active_uid(Some(1000));
        let (old, new) = (Recorder::default(), Recorder::default());
        hub.add(1000, 1, old.clone());
        hub.add(1000, 2, new.clone());
        assert!(*old.closed.lock().unwrap());
        hub.key(30, KeyValue::Up, 0);
        assert_eq!(old.messages(), [ServerMessage::Active]);
        assert_eq!(
            new.messages().last(),
            Some(&ServerMessage::Key {
                code: 30,
                value: KeyValue::Up,
                device: 0
            })
        );
        // The old connection's late removal doesn't remove the new one.
        hub.remove(1000, 1);
        assert_eq!(hub.subscriber_count(), 1);
        hub.remove(1000, 2);
        assert_eq!(hub.subscriber_count(), 0);
    }

    #[test]
    fn failing_subscribers_are_dropped_and_closed() {
        let mut hub = Hub::default();
        hub.set_active_uid(Some(1000));
        let a = Recorder::default();
        hub.add(1000, 1, a.clone());
        *a.fail.lock().unwrap() = true;
        hub.key(30, KeyValue::Down, 0);
        assert_eq!(hub.subscriber_count(), 0);
        assert!(*a.closed.lock().unwrap());
        // Failing on the first write: not kept.
        assert!(!hub.add(1000, 2, a.clone()));
        assert_eq!(hub.subscriber_count(), 0);
    }

    #[test]
    fn device_changes_reach_everyone() {
        let mut hub = Hub::default();
        let (a, b) = (Recorder::default(), Recorder::default());
        hub.add(1, 1, a.clone());
        hub.add(2, 2, b.clone());
        hub.devices_changed();
        assert_eq!(
            a.messages(),
            [ServerMessage::Inactive, ServerMessage::DevicesChanged]
        );
        assert_eq!(
            b.messages(),
            [ServerMessage::Inactive, ServerMessage::DevicesChanged]
        );
    }
}
