//! The sign-in flow (port of `SignIn.swift`): a loopback redirect listener on 127.0.0.1, the browser, the code
//! exchange. Blocking: the app runs it on a background thread and can `cancel()` the receiver from another.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use keyloom_sync::SyncError;
use rustix::event::{PollFd, PollFlags, Timespec};

use crate::http::HttpClient;
use crate::oauth::{
    AccessTokenProvider, CloudCredentials, CloudProvider, CloudProviderKind, CredentialStore,
    OAuth, OAuthRequest,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Redirect {
    Code {
        code: String,
        state: String,
    },
    /// The provider's `error`, with the `state` it echoes (RFC 6749 §4.1.2.1).
    Error {
        error: String,
        state: String,
    },
}

/// Receives the OAuth redirect on `http://127.0.0.1:<random port>` (RFC 8252 §7.3). Bound to the loopback interface
/// only; answers each request with a short page and accepts exactly one redirect whose `state` matches.
pub struct LoopbackReceiver {
    listener: TcpListener,
    port: u16,
    cancelled: AtomicBool,
}

impl LoopbackReceiver {
    /// Starts listening.
    pub fn start() -> Result<Self, SyncError> {
        let fail = |e: std::io::Error| {
            SyncError::Transport(format!("couldn't start the sign-in listener: {e}"))
        };
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(fail)?;
        let port = listener.local_addr().map_err(fail)?.port();
        Ok(LoopbackReceiver {
            listener,
            port,
            cancelled: AtomicBool::new(false),
        })
    }

    /// The redirect URI to register in the authorization request.
    pub fn redirect_uri(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    /// Ends a waiting `code()` (from any thread) with "sign-in was cancelled".
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect((Ipv4Addr::LOCALHOST, self.port)); // wakes the poll
    }

    /// Waits for the browser's redirect. Fails on a provider error (e.g. the user declined), on cancel or after
    /// `timeout`. Requests with another state (or none: favicon, stray requests) are answered and ignored.
    pub fn code(&self, state: &str, timeout: Duration) -> Result<String, SyncError> {
        let deadline = Instant::now() + timeout;
        loop {
            if self.cancelled.load(Ordering::SeqCst) {
                return Err(SyncError::Transport("sign-in was cancelled".into()));
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(SyncError::Transport("the sign-in timed out".into()));
            }
            let ts = Timespec {
                tv_sec: left.as_secs() as _,
                tv_nsec: left.subsec_nanos() as _,
            };
            let mut fds = [PollFd::new(&self.listener, PollFlags::IN)];
            match rustix::event::poll(&mut fds, Some(&ts)) {
                Ok(0) | Err(rustix::io::Errno::INTR) => continue,
                Ok(_) => {}
                Err(e) => {
                    return Err(SyncError::Transport(format!(
                        "sign-in listener failed: {e}"
                    )));
                }
            }
            let Ok((stream, _)) = self.listener.accept() else {
                continue;
            };
            if self.cancelled.load(Ordering::SeqCst) {
                return Err(SyncError::Transport("sign-in was cancelled".into()));
            }
            if let Some(outcome) = Self::handle(stream, state) {
                return outcome;
            }
        }
    }

    /// Answers one connection; Some when it ended the sign-in.
    fn handle(mut stream: TcpStream, expected: &str) -> Option<Result<String, SyncError>> {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
        // The request line may arrive in pieces: read until its end (bounded by size and the read timeout).
        let mut buffer = vec![0u8; 16_384];
        let mut n = 0;
        while n < buffer.len() && !buffer[..n].windows(2).any(|w| w == b"\r\n") {
            match stream.read(&mut buffer[n..]) {
                Ok(0) | Err(_) => break,
                Ok(k) => n += k,
            }
        }
        let text = String::from_utf8_lossy(&buffer[..n]);
        let line = text.split("\r\n").next().unwrap_or("");
        let (page, outcome) = match Self::parse(line) {
            Some(Redirect::Code { code, state }) if !expected.is_empty() && state == expected => (
                "Signed in. You can close this tab and return to Keyloom.",
                Some(Ok(code)),
            ),
            // Only a matching state may end the sign-in: any local user can reach the loopback port.
            Some(Redirect::Error { error: e, state })
                if !expected.is_empty() && state == expected =>
            {
                (
                    "Sign-in was not completed. You can close this tab.",
                    Some(Err(SyncError::Transport(if e == "access_denied" {
                        "sign-in was cancelled".into()
                    } else {
                        format!("sign-in failed ({e})")
                    }))),
                )
            }
            _ => ("Keyloom is waiting for the sign-in.", None), // favicon, a stray request or a wrong state
        };
        let body = format!(
            "<!doctype html><meta charset=utf-8><title>Keyloom</title><p style=\"font:16px system-ui,sans-serif;margin:3em\">{page}</p>"
        );
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = stream.write_all(response.as_bytes());
        let _ = stream.shutdown(Shutdown::Both);
        outcome
    }

    /// "GET /?code=…&state=… HTTP/1.1" → the code and state, or the provider's `error`.
    pub fn parse(request_line: &str) -> Option<Redirect> {
        let parts: Vec<&str> = request_line.split(' ').filter(|p| !p.is_empty()).collect();
        if parts.len() < 2 || parts[0] != "GET" {
            return None;
        }
        let url = url::Url::parse(&format!("http://127.0.0.1{}", parts[1])).ok()?;
        let mut code = None;
        let mut state = None;
        let mut error = None;
        for (k, v) in url.query_pairs() {
            let slot = match k.as_ref() {
                "code" => &mut code,
                "state" => &mut state,
                "error" => &mut error,
                _ => continue,
            };
            if slot.is_none() {
                *slot = Some(v.into_owned()); // first wins, as Swift's uniquingKeysWith
            }
        }
        if let Some(error) = error {
            return Some(Redirect::Error {
                error,
                state: state?,
            });
        }
        Some(Redirect::Code {
            code: code?,
            state: state?,
        })
    }
}

pub struct CloudSignIn;

impl CloudSignIn {
    pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(300);

    /// Opens the provider's sign-in page with `open` (normally `open_in_browser`), waits on `receiver` for the
    /// redirect, exchanges the code and saves the credentials. Returns them with a ready access token, so the first
    /// sync needs no extra refresh.
    pub fn sign_in(
        provider: &CloudProvider,
        http: Arc<dyn HttpClient>,
        store: Arc<dyn CredentialStore>,
        receiver: &LoopbackReceiver,
        timeout: Duration,
        open: impl FnOnce(&str) -> Result<(), SyncError>,
    ) -> Result<(CloudCredentials, AccessTokenProvider), SyncError> {
        let request = OAuthRequest::new(&receiver.redirect_uri());
        open(&request.authorize_url(provider))?;
        let code = receiver.code(&request.state, timeout)?;
        let (creds, token, expires) = OAuth::exchange(&code, &request, provider, &*http)?;
        store.save(&creds, provider.kind)?;
        let tokens =
            AccessTokenProvider::new(provider.clone(), store, http, Some((token, expires)));
        Ok((creds, tokens))
    }

    /// Forgets this device's sign-in. The provider-side grant stays until the user removes it in their account
    /// settings (Google: myaccount.google.com/permissions; Microsoft: account.live.com/consent/Manage).
    pub fn sign_out(kind: CloudProviderKind, store: &dyn CredentialStore) -> Result<(), SyncError> {
        store.delete(kind)
    }
}

/// Opens `url` in the user's browser with `xdg-open` (no shell; the URL is one argument).
pub fn open_in_browser(url: &str) -> Result<(), SyncError> {
    std::process::Command::new("xdg-open")
        .arg(url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(drop)
        .map_err(|e| SyncError::Transport(format!("couldn't open the browser: {e}")))
}
