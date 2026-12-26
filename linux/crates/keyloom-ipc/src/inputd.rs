//! keyloom-inputd ⇄ keyloom-agent protocol (DESIGN.md "Protocols"): binary frames, little-endian `u16` length +
//! payload. The first payload byte is the message tag. Both sides start with a [`Hello`](ServerMessage::Hello) frame
//! carrying [`VERSION`]; a mismatch closes the connection.
//!
//! Decoding is strict: wrong lengths, unknown tags, out-of-range values and invalid UTF-8 are errors, never
//! half-accepted messages. Nothing here logs payloads (key codes are keystrokes).

use std::fmt;
use std::io::{self, Read, Write};

/// Protocol version exchanged in the hello frames.
pub const VERSION: u8 = 1;
/// Largest payload a frame can carry (the length prefix is a `u16`).
pub const MAX_PAYLOAD: usize = u16::MAX as usize;
/// Most steps one [`Request::Type`] can carry: tag + delay + count + 3 bytes per step must fit in a frame.
pub const MAX_TYPE_STEPS: usize = (MAX_PAYLOAD - 7) / 3;
/// Longest [`ServerMessage::Error`] text in bytes.
pub const MAX_ERROR_BYTES: usize = MAX_PAYLOAD - 1;

const T_HELLO: u8 = 0x01;
const T_KEY: u8 = 0x10;
const T_DEVICES_CHANGED: u8 = 0x11;
const T_ACTIVE: u8 = 0x12;
const T_INACTIVE: u8 = 0x13;
const T_TYPED: u8 = 0x20;
const T_ERROR: u8 = 0x21;
const T_PONG: u8 = 0x22;
const T_TYPE: u8 = 0x30;
const T_PING: u8 = 0x31;

/// Why a payload was rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeError {
    Empty,
    UnknownTag(u8),
    /// The payload length doesn't match what the tag requires.
    Length {
        tag: u8,
        len: usize,
    },
    /// A field holds a value outside its range (key value > 2, step `down` not 0/1).
    Value {
        tag: u8,
    },
    Utf8,
    /// Encoding side: the message doesn't fit in one frame.
    TooLarge(usize),
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DecodeError::Empty => write!(f, "empty frame"),
            DecodeError::UnknownTag(t) => write!(f, "unknown message tag 0x{t:02x}"),
            DecodeError::Length { tag, len } => {
                write!(f, "bad length {len} for message tag 0x{tag:02x}")
            }
            DecodeError::Value { tag } => {
                write!(f, "value out of range in message tag 0x{tag:02x}")
            }
            DecodeError::Utf8 => write!(f, "error text is not UTF-8"),
            DecodeError::TooLarge(n) => {
                write!(
                    f,
                    "message of {n} bytes exceeds the {MAX_PAYLOAD}-byte frame limit"
                )
            }
        }
    }
}

impl std::error::Error for DecodeError {}

impl From<DecodeError> for io::Error {
    fn from(e: DecodeError) -> Self {
        io::Error::new(io::ErrorKind::InvalidData, e)
    }
}

/// Key event value, as evdev reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KeyValue {
    Up = 0,
    Down = 1,
    Repeat = 2,
}

impl KeyValue {
    pub fn from_raw(v: i32) -> Option<Self> {
        match v {
            0 => Some(KeyValue::Up),
            1 => Some(KeyValue::Down),
            2 => Some(KeyValue::Repeat),
            _ => None,
        }
    }
}

/// One key transition to type: evdev key code and whether it goes down or up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Step {
    pub code: u16,
    pub down: bool,
}

/// inputd → agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerMessage {
    Hello {
        version: u8,
    },
    /// A key event from keyboard number `device` (stable while the device stays plugged in).
    Key {
        code: u16,
        value: KeyValue,
        device: u16,
    },
    /// A keyboard was plugged in or removed: per-device state (held modifiers) should be reset.
    DevicesChanged,
    /// The agent's user owns the active seat0 session again: events flow.
    Active,
    /// The agent's user lost the active session (switch, other user's lock screen): events are dropped meanwhile.
    Inactive,
    /// Reply to [`Request::Type`]: every step was sent.
    Typed,
    Error(String),
    Pong,
}

/// agent → inputd.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    Hello {
        version: u8,
    },
    /// Type `steps` through the virtual keyboard, waiting `delay_us` microseconds between steps.
    Type {
        steps: Vec<Step>,
        delay_us: u32,
    },
    Ping,
}

/// A message with a binary payload encoding.
pub trait Message: Sized {
    fn encode(&self) -> Result<Vec<u8>, DecodeError>;
    fn decode(payload: &[u8]) -> Result<Self, DecodeError>;
}

fn expect_len(tag: u8, payload: &[u8], len: usize) -> Result<(), DecodeError> {
    if payload.len() == len {
        Ok(())
    } else {
        Err(DecodeError::Length {
            tag,
            len: payload.len(),
        })
    }
}

fn u16_at(p: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([p[i], p[i + 1]])
}

fn checked(v: Vec<u8>) -> Result<Vec<u8>, DecodeError> {
    if v.len() > MAX_PAYLOAD {
        Err(DecodeError::TooLarge(v.len()))
    } else {
        Ok(v)
    }
}

impl Message for ServerMessage {
    fn encode(&self) -> Result<Vec<u8>, DecodeError> {
        let v = match self {
            ServerMessage::Hello { version } => vec![T_HELLO, *version],
            ServerMessage::Key {
                code,
                value,
                device,
            } => {
                let mut v = vec![T_KEY];
                v.extend_from_slice(&code.to_le_bytes());
                v.push(*value as u8);
                v.extend_from_slice(&device.to_le_bytes());
                v
            }
            ServerMessage::DevicesChanged => vec![T_DEVICES_CHANGED],
            ServerMessage::Active => vec![T_ACTIVE],
            ServerMessage::Inactive => vec![T_INACTIVE],
            ServerMessage::Typed => vec![T_TYPED],
            ServerMessage::Error(text) => {
                let mut v = Vec::with_capacity(1 + text.len());
                v.push(T_ERROR);
                v.extend_from_slice(text.as_bytes());
                v
            }
            ServerMessage::Pong => vec![T_PONG],
        };
        checked(v)
    }

    fn decode(p: &[u8]) -> Result<Self, DecodeError> {
        let &tag = p.first().ok_or(DecodeError::Empty)?;
        match tag {
            T_HELLO => expect_len(tag, p, 2).map(|_| ServerMessage::Hello { version: p[1] }),
            T_KEY => {
                expect_len(tag, p, 6)?;
                let value = KeyValue::from_raw(p[3] as i32).ok_or(DecodeError::Value { tag })?;
                Ok(ServerMessage::Key {
                    code: u16_at(p, 1),
                    value,
                    device: u16_at(p, 4),
                })
            }
            T_DEVICES_CHANGED => expect_len(tag, p, 1).map(|_| ServerMessage::DevicesChanged),
            T_ACTIVE => expect_len(tag, p, 1).map(|_| ServerMessage::Active),
            T_INACTIVE => expect_len(tag, p, 1).map(|_| ServerMessage::Inactive),
            T_TYPED => expect_len(tag, p, 1).map(|_| ServerMessage::Typed),
            T_ERROR => std::str::from_utf8(&p[1..])
                .map(|s| ServerMessage::Error(s.to_owned()))
                .map_err(|_| DecodeError::Utf8),
            T_PONG => expect_len(tag, p, 1).map(|_| ServerMessage::Pong),
            _ => Err(DecodeError::UnknownTag(tag)),
        }
    }
}

impl Message for Request {
    fn encode(&self) -> Result<Vec<u8>, DecodeError> {
        let v = match self {
            Request::Hello { version } => vec![T_HELLO, *version],
            Request::Type { steps, delay_us } => {
                if steps.len() > MAX_TYPE_STEPS {
                    return Err(DecodeError::TooLarge(7 + 3 * steps.len()));
                }
                let mut v = Vec::with_capacity(7 + 3 * steps.len());
                v.push(T_TYPE);
                v.extend_from_slice(&delay_us.to_le_bytes());
                v.extend_from_slice(&(steps.len() as u16).to_le_bytes());
                for s in steps {
                    v.extend_from_slice(&s.code.to_le_bytes());
                    v.push(s.down as u8);
                }
                v
            }
            Request::Ping => vec![T_PING],
        };
        checked(v)
    }

    fn decode(p: &[u8]) -> Result<Self, DecodeError> {
        let &tag = p.first().ok_or(DecodeError::Empty)?;
        match tag {
            T_HELLO => expect_len(tag, p, 2).map(|_| Request::Hello { version: p[1] }),
            T_TYPE => {
                if p.len() < 7 {
                    return Err(DecodeError::Length { tag, len: p.len() });
                }
                let delay_us = u32::from_le_bytes([p[1], p[2], p[3], p[4]]);
                let count = u16_at(p, 5) as usize;
                expect_len(tag, p, 7 + 3 * count)?;
                let steps = p[7..]
                    .chunks_exact(3)
                    .map(|c| match c[2] {
                        0 | 1 => Ok(Step {
                            code: u16::from_le_bytes([c[0], c[1]]),
                            down: c[2] == 1,
                        }),
                        _ => Err(DecodeError::Value { tag }),
                    })
                    .collect::<Result<_, _>>()?;
                Ok(Request::Type { steps, delay_us })
            }
            T_PING => expect_len(tag, p, 1).map(|_| Request::Ping),
            _ => Err(DecodeError::UnknownTag(tag)),
        }
    }
}

/// Writes one frame (length prefix + payload) in a single `write_all`.
pub fn write_frame(w: &mut impl Write, payload: &[u8]) -> io::Result<()> {
    if payload.is_empty() {
        return Err(DecodeError::Empty.into());
    }
    let len = u16::try_from(payload.len()).map_err(|_| DecodeError::TooLarge(payload.len()))?;
    let mut buf = Vec::with_capacity(2 + payload.len());
    buf.extend_from_slice(&len.to_le_bytes());
    buf.extend_from_slice(payload);
    w.write_all(&buf)?;
    w.flush()
}

/// Reads one frame's payload. A clean end of stream before the length prefix is `UnexpectedEof`.
pub fn read_frame(r: &mut impl Read) -> io::Result<Vec<u8>> {
    let mut len = [0u8; 2];
    r.read_exact(&mut len)?;
    let len = u16::from_le_bytes(len) as usize;
    if len == 0 {
        return Err(DecodeError::Empty.into());
    }
    let mut payload = vec![0u8; len];
    r.read_exact(&mut payload)?;
    Ok(payload)
}

pub fn write_message(w: &mut impl Write, m: &impl Message) -> io::Result<()> {
    w.write_all(&frame(m)?)?;
    w.flush()
}

pub fn read_message<M: Message>(r: &mut impl Read) -> io::Result<M> {
    Ok(M::decode(&read_frame(r)?)?)
}

/// Encodes `m` as a complete frame (prefix + payload). Encoded payloads are never empty and at most `MAX_PAYLOAD`.
pub fn frame(m: &impl Message) -> Result<Vec<u8>, DecodeError> {
    let payload = m.encode()?;
    let mut out = Vec::with_capacity(2 + payload.len());
    out.extend_from_slice(&(payload.len() as u16).to_le_bytes());
    out.extend_from_slice(&payload);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use std::io::Cursor;

    fn key_value() -> impl Strategy<Value = KeyValue> {
        prop_oneof![
            Just(KeyValue::Up),
            Just(KeyValue::Down),
            Just(KeyValue::Repeat)
        ]
    }

    fn server_message() -> impl Strategy<Value = ServerMessage> {
        prop_oneof![
            any::<u8>().prop_map(|version| ServerMessage::Hello { version }),
            (any::<u16>(), key_value(), any::<u16>()).prop_map(|(code, value, device)| {
                ServerMessage::Key {
                    code,
                    value,
                    device,
                }
            }),
            Just(ServerMessage::DevicesChanged),
            Just(ServerMessage::Active),
            Just(ServerMessage::Inactive),
            Just(ServerMessage::Typed),
            ".{0,200}".prop_map(ServerMessage::Error),
            Just(ServerMessage::Pong),
        ]
    }

    fn request() -> impl Strategy<Value = Request> {
        prop_oneof![
            any::<u8>().prop_map(|version| Request::Hello { version }),
            (
                prop::collection::vec(
                    (any::<u16>(), any::<bool>()).prop_map(|(code, down)| Step { code, down }),
                    0..300
                ),
                any::<u32>()
            )
                .prop_map(|(steps, delay_us)| Request::Type { steps, delay_us }),
            Just(Request::Ping),
        ]
    }

    proptest! {
        #[test]
        fn server_messages_round_trip(m in server_message()) {
            let bytes = frame(&m).unwrap();
            prop_assert_eq!(read_message::<ServerMessage>(&mut Cursor::new(bytes)).unwrap(), m);
        }

        #[test]
        fn requests_round_trip(m in request()) {
            let bytes = frame(&m).unwrap();
            prop_assert_eq!(read_message::<Request>(&mut Cursor::new(bytes)).unwrap(), m);
        }

        #[test]
        fn garbage_never_panics(bytes in prop::collection::vec(any::<u8>(), 0..512)) {
            let _ = ServerMessage::decode(&bytes);
            let _ = Request::decode(&bytes);
            let _ = read_message::<Request>(&mut Cursor::new(&bytes));
        }

        #[test]
        fn truncated_frames_fail(m in request(), cut in 0usize..1000) {
            let bytes = frame(&m).unwrap();
            let cut = cut % bytes.len();
            prop_assert!(read_message::<Request>(&mut Cursor::new(&bytes[..cut])).is_err());
        }

        #[test]
        fn trailing_or_missing_payload_bytes_fail(m in server_message(), extra in any::<u8>()) {
            let mut p = m.encode().unwrap();
            // Error text has no fixed length: an extra byte is still a valid (different) message.
            if !matches!(m, ServerMessage::Error(_)) {
                p.push(extra);
                prop_assert!(ServerMessage::decode(&p).is_err());
                p.pop();
                if p.len() > 1 {
                    p.pop();
                    prop_assert!(ServerMessage::decode(&p).is_err());
                }
            }
        }
    }

    #[test]
    fn wire_format_is_little_endian_and_stable() {
        let key = ServerMessage::Key {
            code: 0x1e,
            value: KeyValue::Down,
            device: 0x0102,
        };
        assert_eq!(frame(&key).unwrap(), [6, 0, 0x10, 0x1e, 0, 1, 0x02, 0x01]);
        let t = Request::Type {
            steps: vec![
                Step {
                    code: 30,
                    down: true,
                },
                Step {
                    code: 30,
                    down: false,
                },
            ],
            delay_us: 1000,
        };
        assert_eq!(
            frame(&t).unwrap(),
            [13, 0, 0x30, 0xe8, 0x03, 0, 0, 2, 0, 30, 0, 1, 30, 0, 0]
        );
        assert_eq!(
            frame(&Request::Hello { version: VERSION }).unwrap(),
            [2, 0, 1, 1]
        );
    }

    #[test]
    fn oversized_messages_are_refused_on_encode() {
        let steps = vec![
            Step {
                code: 1,
                down: true
            };
            MAX_TYPE_STEPS + 1
        ];
        assert!(matches!(
            Request::Type { steps, delay_us: 0 }.encode(),
            Err(DecodeError::TooLarge(_))
        ));
        let max = vec![
            Step {
                code: 1,
                down: true
            };
            MAX_TYPE_STEPS
        ];
        let bytes = frame(&Request::Type {
            steps: max.clone(),
            delay_us: 0,
        })
        .unwrap();
        assert_eq!(
            read_message::<Request>(&mut Cursor::new(bytes)).unwrap(),
            Request::Type {
                steps: max,
                delay_us: 0
            }
        );
        assert!(
            ServerMessage::Error("x".repeat(MAX_ERROR_BYTES + 1))
                .encode()
                .is_err()
        );
        assert!(
            ServerMessage::Error("x".repeat(MAX_ERROR_BYTES))
                .encode()
                .is_ok()
        );
        assert!(write_frame(&mut Vec::new(), &vec![1; MAX_PAYLOAD + 1]).is_err());
    }

    #[test]
    fn garbled_frames_are_rejected() {
        let bad: &[&[u8]] = &[
            &[0, 0],                      // zero-length frame
            &[1, 0, 0x7f],                // unknown tag
            &[6, 0, 0x10, 1, 0, 3, 0, 0], // key value 3
            &[2, 0, 0x11, 0],             // trailing byte
            &[1, 0, 0x01],                // hello without version
            &[3, 0, 0x21, 0xff, 0xfe],    // error text not UTF-8
            &[5, 0, 0x10, 1, 0],          // short read: prefix says 5, 3 bytes present
        ];
        for b in bad {
            assert!(
                read_message::<ServerMessage>(&mut Cursor::new(b)).is_err(),
                "{b:?}"
            );
        }
        let bad_req: &[&[u8]] = &[
            &[7, 0, 0x30, 0, 0, 0, 0, 1, 0],            // count 1, no steps
            &[10, 0, 0x30, 0, 0, 0, 0, 1, 0, 30, 0, 2], // down = 2
            &[6, 0, 0x30, 0, 0, 0, 0, 0],               // header too short
            &[2, 0, 0x31, 0],                           // ping with payload
            &[1, 0, 0x10],                              // server tag sent as a request
        ];
        for b in bad_req {
            assert!(
                read_message::<Request>(&mut Cursor::new(b)).is_err(),
                "{b:?}"
            );
        }
    }

    #[test]
    fn frames_stream_back_to_back() {
        let mut buf = Vec::new();
        write_message(&mut buf, &ServerMessage::Hello { version: VERSION }).unwrap();
        write_message(&mut buf, &ServerMessage::Active).unwrap();
        write_message(&mut buf, &ServerMessage::Error("nope".into())).unwrap();
        let mut c = Cursor::new(buf);
        assert_eq!(
            read_message::<ServerMessage>(&mut c).unwrap(),
            ServerMessage::Hello { version: 1 }
        );
        assert_eq!(
            read_message::<ServerMessage>(&mut c).unwrap(),
            ServerMessage::Active
        );
        assert_eq!(
            read_message::<ServerMessage>(&mut c).unwrap(),
            ServerMessage::Error("nope".into())
        );
        assert_eq!(
            read_message::<ServerMessage>(&mut c).unwrap_err().kind(),
            io::ErrorKind::UnexpectedEof
        );
    }
}
