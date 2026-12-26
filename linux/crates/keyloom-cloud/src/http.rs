//! Blocking HTTP for the cloud transports (port of `CloudHTTP.swift`). `SyncTransport` is synchronous and the engine
//! runs on its own background thread. Tests inject a fake `HttpClient`; nothing here retries or logs bodies (they are
//! ciphertext or tokens) or URLs.

use std::io::Read;
use std::sync::Arc;
use std::time::Duration;

use keyloom_sync::SyncError;

use crate::oauth::AccessTokenProvider;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpRequest {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl HttpRequest {
    pub fn new(method: &str, url: impl Into<String>) -> Self {
        HttpRequest {
            method: method.into(),
            url: url.into(),
            headers: Vec::new(),
            body: Vec::new(),
        }
    }

    pub fn with_body(mut self, body: Vec<u8>, content_type: &str) -> Self {
        self.body = body;
        self.set_header("Content-Type", content_type);
        self
    }

    /// Replaces any header of the same name (case-insensitive), as `URLRequest.setValue` does.
    pub fn set_header(&mut self, name: &str, value: &str) {
        self.headers.retain(|(n, _)| !n.eq_ignore_ascii_case(name));
        self.headers.push((name.into(), value.into()));
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        find(&self.headers, name)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl HttpResponse {
    pub fn header(&self, name: &str) -> Option<&str> {
        find(&self.headers, name)
    }
}

fn find<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

/// Sends one request and waits for the answer. Every status is returned; only network failures are errors.
pub trait HttpClient: Send + Sync {
    fn send(&self, request: &HttpRequest) -> Result<HttpResponse, SyncError>;
}

/// ureq + rustls (Mozilla's root certificates, bundled). No cookies, no cache, HTTPS only. Redirects are followed
/// (OneDrive downloads answer 302) and ureq drops the `Authorization` header when it follows one.
pub struct UreqHttpClient {
    agent: ureq::Agent,
}

impl UreqHttpClient {
    /// Above `SyncLimits::max_envelope_bytes` (8 MiB).
    pub const MAX_RESPONSE_BYTES: usize = 16 << 20;

    pub fn new(timeout: Duration) -> Self {
        UreqHttpClient {
            agent: ureq::AgentBuilder::new()
                .timeout(timeout)
                .redirects(5)
                .https_only(true)
                .build(),
        }
    }
}

impl Default for UreqHttpClient {
    fn default() -> Self {
        Self::new(Duration::from_secs(60))
    }
}

impl HttpClient for UreqHttpClient {
    fn send(&self, request: &HttpRequest) -> Result<HttpResponse, SyncError> {
        if !request.url.starts_with("https://") {
            return Err(SyncError::Transport("refusing a non-HTTPS request".into()));
        }
        let mut r = self.agent.request(&request.method, &request.url);
        for (name, value) in &request.headers {
            r = r.set(name, value);
        }
        let answer = if request.body.is_empty() && request.method == "GET" {
            r.call()
        } else {
            r.send_bytes(&request.body)
        };
        let response = match answer {
            Ok(r) | Err(ureq::Error::Status(_, r)) => r,
            Err(ureq::Error::Transport(t)) => {
                return Err(SyncError::Transport(format!(
                    "the network request failed ({})",
                    t.kind()
                )));
            }
        };
        let status = response.status();
        let headers = response
            .headers_names()
            .into_iter()
            .filter_map(|n| response.header(&n).map(|v| (n.clone(), v.to_string())))
            .collect();
        let mut body = Vec::new();
        response
            .into_reader()
            .take(Self::MAX_RESPONSE_BYTES as u64 + 1)
            .read_to_end(&mut body)
            .map_err(|_| SyncError::Transport("the server's answer was cut off".into()))?;
        if body.len() > Self::MAX_RESPONSE_BYTES {
            return Err(SyncError::Transport(
                "the server sent an oversized response".into(),
            ));
        }
        Ok(HttpResponse {
            status,
            headers,
            body,
        })
    }
}

/// Adds a fresh access token to every request and retries once with a new token on 401. Statuses ≥ 400 other than
/// the ones a transport handles itself (`allowed`, e.g. 404) become `SyncError::Transport`.
pub struct AuthorizedClient {
    pub http: Arc<dyn HttpClient>,
    pub tokens: Arc<AccessTokenProvider>,
    pub provider: String,
}

impl AuthorizedClient {
    pub fn new(
        http: Arc<dyn HttpClient>,
        tokens: Arc<AccessTokenProvider>,
        provider: impl Into<String>,
    ) -> Self {
        AuthorizedClient {
            http,
            tokens,
            provider: provider.into(),
        }
    }

    pub fn send(&self, request: HttpRequest, allowed: &[u16]) -> Result<HttpResponse, SyncError> {
        let mut r = request;
        r.set_header(
            "Authorization",
            &format!("Bearer {}", self.tokens.access_token(false)?),
        );
        let mut response = self.http.send(&r)?;
        if response.status == 401 {
            r.set_header(
                "Authorization",
                &format!("Bearer {}", self.tokens.access_token(true)?),
            );
            response = self.http.send(&r)?;
        }
        let status = response.status;
        if (200..300).contains(&status) || allowed.contains(&status) {
            return Ok(response);
        }
        let p = &self.provider;
        Err(SyncError::Transport(match status {
            401 | 403 => format!("{p} refused access. Sign in again in Settings → Sync"),
            429 => format!("{p} asked Keyloom to slow down; sync will retry later"),
            507 => format!("your {p} storage is full"),
            _ => format!("{p} answered with HTTP status {status}"),
        }))
    }
}

/// RFC 3986 percent-encoding: everything but `A–Z a–z 0–9` and the bytes in `keep` becomes `%XX`.
pub(crate) fn percent_encode(s: &str, keep: &[u8]) -> String {
    let mut out = String::with_capacity(s.len());
    for &b in s.as_bytes() {
        if b.is_ascii_alphanumeric() || keep.contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// `application/x-www-form-urlencoded` body; unreserved characters only, so `+` and `&` in values survive.
pub(crate) fn form_body(fields: &[(&str, &str)]) -> String {
    fields
        .iter()
        .map(|(k, v)| {
            format!(
                "{}={}",
                percent_encode(k, b"-._~"),
                percent_encode(v, b"-._~")
            )
        })
        .collect::<Vec<_>>()
        .join("&")
}

/// `base?query` with form-encoded parameters (no `?` when there are none).
pub(crate) fn url_with_query(base: &str, query: &[(&str, &str)]) -> String {
    if query.is_empty() {
        base.to_string()
    } else {
        format!("{base}?{}", form_body(query))
    }
}

/// Only an `https://` URL on `host` itself (or, with `subdomains`, any subdomain of it) passes. Server-supplied links
/// carry our bearer token, so nothing else is ever followed.
pub(crate) fn is_https_on(link: &str, host: &str, subdomains: bool) -> bool {
    let Ok(u) = url::Url::parse(link) else {
        return false;
    };
    let Some(h) = u.host_str() else { return false };
    u.scheme() == "https"
        && (h == host || (subdomains && h.ends_with(&format!(".{host}"))))
        && u.username().is_empty()
        && u.password().is_none()
}
