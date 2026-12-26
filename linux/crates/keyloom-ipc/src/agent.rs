//! keyloom-app / keyloom CLI ⇄ keyloom-agent protocol (DESIGN.md "Protocols"): newline-delimited JSON over the agent
//! socket (`Paths::agent_socket()`, mode 0600, the peer's uid must equal the agent's). One object per line, tagged by
//! `"type"`. Port of `macos/Sources/KeyloomIPC` (`AgentXPC`, `InteractiveXPC`), with Linux transport.
//!
//! Requests and replies are strictly in order on a connection. A connection that sent [`Request::Subscribe`] also
//! receives events ([`Reply::PresentForm`], [`Reply::StatusChanged`]) between replies; [`AgentClient::call`] skips them.
//! Deliberately small, as on macOS: no keystrokes or buffer contents, no snippet data (that goes through the
//! database), no file paths, no shell. Lines longer than [`MAX_LINE_BYTES`] close the connection; anything that doesn't
//! decode is an [`Reply::Error`], never half-accepted.
//!
//! Flow of an interactive expansion (forms), as on macOS:
//! 1. The agent matches an interactive template, captures the insertion context, stores ONE pending [`FormRequest`]
//!    (expires after [`FORM_TIMEOUT`]) and sends [`Reply::PresentForm`] to subscribed apps. With no app subscribed it
//!    activates the app over D-Bus (`org.freedesktop.Application.ActivateAction("show-forms")` on `APP_ID`) and waits
//!    up to [`APP_ACTIVATION_TIMEOUT`] for it to subscribe.
//! 2. The app shows a native form and answers with [`Request::SubmitForm`] or [`Request::CancelForm`]
//!    ([`Request::PendingForm`] fetches the waiting request at launch).
//! 3. The agent evaluates (counters committed first), waits briefly for focus to return to the original app, verifies
//!    the context and types; otherwise it replies [`FormOutcome::ContextLost`] with the text for an explicit Copy.
//!
//! Request ids are random UUIDs; a response for an unknown, expired or already-answered id is rejected.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

use chrono::{DateTime, Utc};
use keyloom_core::AgentStatus;
use keyloom_core::model::iso8601;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// Version handshake; a client refuses an agent with a different protocol version (macOS `AgentIPC.protocolVersion`).
pub const PROTOCOL_VERSION: u32 = 2;
/// Upper bound on simultaneous connections the agent accepts; requests are tiny and connections short-lived.
pub const MAX_CONNECTIONS: usize = 4;
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(2);
/// A waiting form request expires after this long.
pub const FORM_TIMEOUT: Duration = Duration::from_secs(120);
/// Client-side timeout for `submit_form`: the agent may wait up to 1.5 s for focus to return, evaluate (≤ 250 ms) and
/// commit counters (≤ 200 ms busy timeout), which can exceed [`REQUEST_TIMEOUT`].
pub const FORM_SUBMIT_TIMEOUT: Duration = Duration::from_secs(5);
/// Client-side timeout for `reload`: a large library or a busy database takes longer than a status query.
pub const RELOAD_TIMEOUT: Duration = Duration::from_secs(30);
/// Form requests and submitted values are each bounded by this (JSON bytes).
pub const MAX_PAYLOAD_BYTES: usize = 256 * 1024;
/// Longest line either side accepts: one payload plus its envelope.
pub const MAX_LINE_BYTES: usize = MAX_PAYLOAD_BYTES + 16 * 1024;
/// GAction the agent activates on the app when a form waits and no app is subscribed.
pub const SHOW_FORMS_ACTION: &str = "show-forms";
/// How long the agent waits for an activated app to subscribe before dropping the form request.
pub const APP_ACTIVATION_TIMEOUT: Duration = Duration::from_secs(5);

/// What the app needs to render the form. `fields` is the JSON array of `TemplateField` (keyloom-templates), kept
/// opaque here so keyloom-ipc doesn't depend on the template crate (macOS keeps it as opaque `Data` for the same reason).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FormRequest {
    pub id: String,
    pub shortcut: String,
    pub title: String,
    pub template_source: String,
    pub fields: serde_json::Value,
    #[serde(with = "iso8601")]
    pub created_at: DateTime<Utc>,
    #[serde(with = "iso8601")]
    pub expires_at: DateTime<Utc>,
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

impl FormRequest {
    /// JSON, refused when larger than [`MAX_PAYLOAD_BYTES`] (a template with huge labels never becomes a request).
    pub fn encoded(&self) -> io::Result<Vec<u8>> {
        let data = serde_json::to_vec(self).map_err(|e| invalid(e.to_string()))?;
        if data.len() > MAX_PAYLOAD_BYTES {
            return Err(invalid("the form request is too large"));
        }
        Ok(data)
    }

    /// Strict decode: bounded size, `fields` must be an array, every field present with its type.
    pub fn decode(data: &[u8]) -> io::Result<Self> {
        if data.len() > MAX_PAYLOAD_BYTES {
            return Err(invalid("the form request is too large"));
        }
        let r: FormRequest = serde_json::from_slice(data).map_err(|e| invalid(e.to_string()))?;
        r.validate()?;
        Ok(r)
    }

    fn validate(&self) -> io::Result<()> {
        if !self.fields.is_array() {
            return Err(invalid("form fields must be a list"));
        }
        Ok(())
    }
}

/// How a submitted form ended (macOS `FormOutcome`, raw values kept).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FormOutcome {
    /// Evaluated, counters committed, and typed into the original app.
    Inserted,
    /// The request id is unknown, expired, or was already answered.
    UnknownRequest,
    /// Field values failed validation; `message` explains; the request stays open.
    Invalid,
    /// Evaluation or the counter commit failed; nothing typed, no text returned, counters rolled back.
    Failed,
    /// Evaluated, but the original app/context couldn't be verified: nothing typed; text returned so the user can copy
    /// it explicitly. Any counter in it was committed before the reply: a gap if never copied, never a duplicate.
    ContextLost,
    /// Cancelled before evaluation: no counter was reserved.
    Cancelled,
}

impl FormOutcome {
    /// The Swift `rawValue`.
    pub fn raw_value(self) -> i32 {
        match self {
            FormOutcome::Inserted => 0,
            FormOutcome::UnknownRequest => 1,
            FormOutcome::Invalid => 2,
            FormOutcome::Failed => 3,
            FormOutcome::ContextLost => 4,
            FormOutcome::Cancelled => 5,
        }
    }
}

/// Client → agent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    // Unit variants ignore extra fields (serde's internally tagged enums); every variant with data denies them.
    /// Version handshake; answered with [`Reply::Hello`].
    Hello {
        version: u32,
    },
    /// Live state: [`Reply::Status`].
    Status,
    /// Pauses matching; persisted by the agent, so it survives restarts. [`Reply::Paused`].
    Pause,
    Resume,
    /// Re-reads the store; answered with [`Reply::Reloaded`] once that reload is done. Writers that only notify
    /// (`ChangeNotification`) send this line and close without reading.
    Reload,
    /// Stops the agent ([`Reply::Ok`], then it exits 0).
    Shutdown,
    /// This connection also receives events ([`Reply::PresentForm`], [`Reply::StatusChanged`]). [`Reply::Ok`].
    Subscribe,
    /// The waiting form request: [`Reply::Form`].
    PendingForm,
    /// Field values as `{name: TemplateFieldValue}` JSON. [`Reply::FormResult`].
    SubmitForm {
        id: String,
        values: serde_json::Value,
    },
    /// [`Reply::Cancelled`].
    CancelForm {
        id: String,
    },
}

/// The agent's live state (macOS `status(reply:)`, plus what the Linux onboarding checks).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusReply {
    /// Snippets in the current index.
    pub snippet_count: usize,
    /// Handled reload requests.
    pub generation: u64,
    /// Key events arrive: connected to keyloom-inputd, authenticated, and this user's session is active.
    pub listen: bool,
    /// Typing works: connected, active, and the virtual keyboard didn't fail.
    pub post: bool,
    pub paused: bool,
    pub agent_version: String,
    /// The published `AgentStatus` (also in `agent-state.json`).
    pub agent_status: AgentStatus,
    /// XKB layout in use, e.g. `de(nodeadkeys)`, and where it came from (`setting`, `gnome`, `kde`, …).
    pub layout: String,
    pub layout_source: String,
    /// Focused-app detection backend (`x11`, `wlroots`, `kde`, `unknown`): exclusions and terminal safety need one.
    pub focus_backend: String,
    /// A clipboard tool exists, so characters the layout can't type and long terminal text are pasted. Without one the
    /// agent falls back to Ctrl+Shift+U Unicode entry (GTK/IBus only).
    pub paste_available: bool,
}

/// Agent → client: replies, and events for subscribed connections.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Reply {
    Hello {
        version: u32,
        #[serde(rename = "agentVersion")]
        agent_version: String,
    },
    Status(StatusReply),
    Paused {
        paused: bool,
    },
    Reloaded {
        generation: u64,
        #[serde(rename = "snippetCount")]
        snippet_count: usize,
    },
    Ok,
    Form {
        request: Option<FormRequest>,
    },
    FormResult {
        outcome: FormOutcome,
        /// For `invalid` / `failed`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
        /// The expanded text, only for `contextLost`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
    },
    Cancelled {
        cancelled: bool,
    },
    Error {
        message: String,
    },
    /// Event: a form request is waiting; show it.
    PresentForm {
        request: FormRequest,
    },
    /// Event: the published status changed.
    StatusChanged {
        status: AgentStatus,
    },
}

impl Reply {
    /// Pushed to subscribers rather than sent in answer to a request.
    pub fn is_event(&self) -> bool {
        matches!(
            self,
            Reply::PresentForm { .. } | Reply::StatusChanged { .. }
        )
    }
}

/// One JSON line (with its `\n`); refused when longer than [`MAX_LINE_BYTES`].
pub fn encode_line<T: Serialize>(message: &T) -> io::Result<Vec<u8>> {
    let mut line = serde_json::to_vec(message).map_err(|e| invalid(e.to_string()))?;
    line.push(b'\n');
    if line.len() > MAX_LINE_BYTES {
        return Err(invalid(format!(
            "message of {} bytes exceeds the {MAX_LINE_BYTES}-byte line limit",
            line.len()
        )));
    }
    Ok(line)
}

/// Writes one line in a single `write_all`.
pub fn write_line<T: Serialize>(w: &mut impl Write, message: &T) -> io::Result<()> {
    w.write_all(&encode_line(message)?)?;
    w.flush()
}

/// Decodes one line's JSON (without its newline). Requests and replies validate their form payloads too.
pub fn decode_line<T: DeserializeOwned + Validate>(line: &[u8]) -> io::Result<T> {
    if line.len() > MAX_LINE_BYTES {
        return Err(invalid("line too long"));
    }
    // Objects only: serde would also accept the sequence form of a tagged enum (`["reload"]`).
    if line.first() != Some(&b'{') {
        return Err(invalid("a message must be a JSON object"));
    }
    let m: T = serde_json::from_slice(line).map_err(|e| invalid(e.to_string()))?;
    m.validate()?;
    Ok(m)
}

/// Checks beyond the JSON shape.
pub trait Validate {
    fn validate(&self) -> io::Result<()>;
}

impl Validate for Request {
    fn validate(&self) -> io::Result<()> {
        Ok(())
    }
}

impl Validate for Reply {
    fn validate(&self) -> io::Result<()> {
        match self {
            Reply::Form { request: Some(r) } | Reply::PresentForm { request: r } => r.validate(),
            _ => Ok(()),
        }
    }
}

/// Reads bounded lines: a line longer than [`MAX_LINE_BYTES`] is an `InvalidData` error (the connection must then be
/// closed: the rest of that line can't be skipped safely), a clean end of stream is `Ok(None)`, a partial last line
/// is `UnexpectedEof`.
pub struct LineReader<R> {
    inner: BufReader<R>,
    buf: Vec<u8>,
}

impl<R: Read> LineReader<R> {
    pub fn new(inner: R) -> Self {
        LineReader {
            inner: BufReader::new(inner),
            buf: Vec::new(),
        }
    }

    pub fn get_ref(&self) -> &R {
        self.inner.get_ref()
    }

    /// The next line without its newline.
    pub fn read_line(&mut self) -> io::Result<Option<&[u8]>> {
        self.buf.clear();
        let limit = MAX_LINE_BYTES as u64 + 1;
        let n = (&mut self.inner)
            .take(limit)
            .read_until(b'\n', &mut self.buf)?;
        if n == 0 {
            return Ok(None);
        }
        if self.buf.last() != Some(&b'\n') {
            return Err(if self.buf.len() as u64 >= limit {
                invalid("line too long")
            } else {
                io::Error::new(io::ErrorKind::UnexpectedEof, "partial line")
            });
        }
        self.buf.pop();
        Ok(Some(&self.buf))
    }

    pub fn read_message<T: DeserializeOwned + Validate>(&mut self) -> io::Result<Option<T>> {
        match self.read_line()? {
            None => Ok(None),
            Some(line) => decode_line(line).map(Some),
        }
    }
}

/// The uid of the process at the other end of a Unix socket (`SO_PEERCRED`). Linux only; elsewhere `Unsupported`.
pub fn peer_uid(stream: &UnixStream) -> io::Result<u32> {
    #[cfg(target_os = "linux")]
    {
        Ok(rustix::net::sockopt::socket_peercred(stream)?.uid.as_raw())
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = stream;
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "peer credentials are only available on Linux",
        ))
    }
}

/// This process's real uid.
pub fn own_uid() -> u32 {
    rustix::process::getuid().as_raw()
}

/// Whether a peer with uid `peer` may talk to a process running as `own`: the same user only.
pub fn peer_allowed(peer: u32, own: u32) -> bool {
    peer == own
}

/// The agent socket's check: the peer must run as our own uid. `PermissionDenied` otherwise (and when the credentials
/// can't be read: fail closed).
pub fn check_peer(stream: &UnixStream) -> io::Result<()> {
    let peer = peer_uid(stream)?;
    if peer_allowed(peer, own_uid()) {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("peer uid {peer} is not this user"),
        ))
    }
}

/// A client connection to the agent (app, CLI): handshake, then request/reply calls; events are returned by
/// [`AgentClient::next_event`] for subscribed connections.
pub struct AgentClient {
    reader: LineReader<UnixStream>,
    writer: UnixStream,
    pub agent_version: String,
}

impl AgentClient {
    /// Connects and runs the version handshake; a different protocol version is an error (the agent must be updated
    /// or restarted together with the app).
    pub fn connect(socket: &Path) -> io::Result<Self> {
        Self::handshake(UnixStream::connect(socket)?)
    }

    pub fn handshake(stream: UnixStream) -> io::Result<Self> {
        stream.set_read_timeout(Some(REQUEST_TIMEOUT))?;
        stream.set_write_timeout(Some(REQUEST_TIMEOUT))?;
        let mut client = AgentClient {
            reader: LineReader::new(stream.try_clone()?),
            writer: stream,
            agent_version: String::new(),
        };
        match client.call(
            &Request::Hello {
                version: PROTOCOL_VERSION,
            },
            REQUEST_TIMEOUT,
        )? {
            Reply::Hello {
                version,
                agent_version,
            } if version == PROTOCOL_VERSION => {
                client.agent_version = agent_version;
                Ok(client)
            }
            Reply::Hello { version, .. } => Err(invalid(format!(
                "the agent speaks protocol version {version}, this program {PROTOCOL_VERSION}"
            ))),
            other => Err(invalid(format!("unexpected handshake reply {other:?}"))),
        }
    }

    /// Sends `request` and returns its reply, skipping events, waiting at most `timeout` per read.
    pub fn call(&mut self, request: &Request, timeout: Duration) -> io::Result<Reply> {
        write_line(&mut self.writer, request)?;
        self.writer.set_read_timeout(Some(timeout))?;
        loop {
            match self.reader.read_message::<Reply>()? {
                None => return Err(io::ErrorKind::UnexpectedEof.into()),
                Some(r) if r.is_event() => continue,
                Some(r) => return Ok(r),
            }
        }
    }

    /// The next message on a subscribed connection, blocking without a timeout (None: the agent closed it).
    pub fn next_event(&mut self) -> io::Result<Option<Reply>> {
        // Fails (EINVAL) on some systems once the peer closed; the read then reports the real state.
        let _ = self.writer.set_read_timeout(None);
        self.reader.read_message()
    }
}

#[cfg(test)]
mod tests;
