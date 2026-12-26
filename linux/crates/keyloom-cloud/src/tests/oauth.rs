//! Port of OAuthTests.swift, plus Linux additions: build-time configuration, credential files, loopback cancel and
//! timeout, and a full sign-in against the fake token endpoint.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::Utc;
use keyloom_sync::{KeyStoreBackend, SyncError};
use serde_json::json;

use super::fake::*;
use crate::*;

/// RFC 7636 appendix B test vector.
#[test]
fn pkce_challenge_matches_the_rfc_example() {
    let r = OAuthRequest::with_values(
        "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk",
        "s",
        "http://127.0.0.1:1",
    );
    assert_eq!(r.challenge(), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
}

#[test]
fn fresh_requests_use_random_url_safe_values() {
    let (a, b) = (OAuthRequest::new("x"), OAuthRequest::new("x"));
    assert!(a.verifier != b.verifier && a.state != b.state);
    assert!(a.verifier.len() >= 43); // RFC 7636: 43–128 characters
    assert!(
        a.verifier
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    );
}

#[test]
fn authorize_url_carries_pkce_scopes_and_state() {
    let r = OAuthRequest::with_values("v", "st+ate", "http://127.0.0.1:5555");
    let url = r.authorize_url(&CloudProvider::google("cid", Some("sec")));
    let items = query(&url);
    assert_eq!(host(&url), "accounts.google.com");
    assert!(items["client_id"] == "cid" && items["redirect_uri"] == "http://127.0.0.1:5555");
    assert!(items["code_challenge_method"] == "S256" && items["code_challenge"] == r.challenge());
    assert!(items["scope"].contains("drive.appdata") && items["access_type"] == "offline");
    assert_eq!(items["state"], "st+ate"); // "+" encoded, not read as a space
    assert!(!url.contains("client_secret")); // never in the browser URL
}

#[test]
fn exchange_saves_the_refresh_token_and_email() {
    // {"email":"a@example.com"} as an unsigned JWT payload.
    let id_token = format!(
        "e30.{}.sig",
        URL_SAFE_NO_PAD.encode(br#"{"email":"a@example.com"}"#)
    );
    let http = FakeHttp::new(move |_| {
        Reply::json(
            json!({"access_token": "at", "expires_in": 3599, "refresh_token": "rt", "id_token": id_token}),
        )
    });
    let request = OAuthRequest::with_values("v", "s", "http://127.0.0.1:1");
    let (creds, token, _) =
        OAuth::exchange("c", &request, &CloudProvider::microsoft("m"), &*http).unwrap();
    assert_eq!(
        creds,
        CloudCredentials {
            refresh_token: "rt".into(),
            account: "a@example.com".into()
        }
    );
    assert_eq!(token, "at");
    let body = String::from_utf8(http.requests()[0].body.clone()).unwrap();
    assert!(
        body.contains("code_verifier=v")
            && body.contains("grant_type=authorization_code")
            && !body.contains("client_secret")
    );
}

#[test]
fn exchange_without_a_refresh_token_fails() {
    let http = FakeHttp::new(|_| Reply::json(json!({"access_token": "at"})));
    assert!(
        OAuth::exchange(
            "c",
            &OAuthRequest::new("x"),
            &CloudProvider::google("g", None),
            &*http
        )
        .is_err()
    );
}

#[test]
fn access_tokens_refresh_when_expired_and_keep_rotated_refresh_tokens() {
    let store = Arc::new(InMemoryCredentialStore::new());
    store
        .save(
            &CloudCredentials {
                refresh_token: "old".into(),
                account: "a".into(),
            },
            CloudProviderKind::OneDrive,
        )
        .unwrap();
    let issued = Arc::new(AtomicUsize::new(0));
    let i = issued.clone();
    let http = FakeHttp::new(move |_| {
        let n = i.fetch_add(1, Ordering::SeqCst) + 1;
        Reply::json(
            json!({"access_token": format!("at{n}"), "expires_in": 3600, "refresh_token": "new"}),
        )
    });
    let tokens = AccessTokenProvider::new(
        CloudProvider::microsoft("m"),
        store.clone(),
        http,
        Some(("stale".into(), Utc::now() + chrono::Duration::seconds(30))),
    );
    assert_eq!(tokens.access_token(false).unwrap(), "at1"); // < 60 s left: refreshed
    assert_eq!(tokens.access_token(false).unwrap(), "at1"); // cached
    assert_eq!(
        store
            .load(CloudProviderKind::OneDrive)
            .unwrap()
            .unwrap()
            .refresh_token,
        "new"
    ); // Microsoft rotation kept
    assert_eq!(tokens.access_token(true).unwrap(), "at2");
}

#[test]
fn revoked_sign_in_asks_to_sign_in_again() {
    let store = Arc::new(InMemoryCredentialStore::new());
    store
        .save(
            &CloudCredentials {
                refresh_token: "rt".into(),
                account: "a".into(),
            },
            CloudProviderKind::GoogleDrive,
        )
        .unwrap();
    let tokens = AccessTokenProvider::new(
        CloudProvider::google("g", None),
        store,
        FakeHttp::new(|_| Reply::json_status(json!({"error": "invalid_grant"}), 400)),
        None,
    );
    assert_eq!(
        tokens.access_token(false).unwrap_err(),
        SyncError::Transport(
            "the sign-in has expired or was revoked. Sign in again in Settings → Sync".into()
        )
    );
}

#[test]
fn signed_out_provider_asks_to_sign_in() {
    let tokens = AccessTokenProvider::new(
        CloudProvider::google("g", None),
        Arc::new(InMemoryCredentialStore::new()),
        FakeHttp::new(|_| Reply::ok()),
        None,
    );
    assert_eq!(
        tokens.access_token(false).unwrap_err(),
        SyncError::Transport(
            "not signed in to Google Drive. Sign in again in Settings → Sync".into()
        )
    );
}

#[test]
fn authorized_client_retries_once_with_a_fresh_token_on_401() {
    let store = Arc::new(InMemoryCredentialStore::new());
    store
        .save(
            &CloudCredentials {
                refresh_token: "rt".into(),
                account: "a".into(),
            },
            CloudProviderKind::GoogleDrive,
        )
        .unwrap();
    let http = FakeHttp::new(|r| {
        if host(&r.url) == "oauth2.googleapis.com" {
            return Reply::json(json!({"access_token": "fresh", "expires_in": 3600}));
        }
        if r.header("Authorization") == Some("Bearer fresh") {
            Reply::ok()
        } else {
            Reply::status(401)
        }
    });
    let provider = CloudProvider::google("g", None);
    let tokens = AccessTokenProvider::new(
        provider,
        store,
        http.clone(),
        Some(("old".into(), far_future())),
    );
    let client = AuthorizedClient::new(http, Arc::new(tokens), "Google Drive");
    let response = client
        .send(HttpRequest::new("GET", "https://www.googleapis.com/x"), &[])
        .unwrap();
    assert_eq!(response.status, 200);
}

#[test]
fn authorized_client_maps_error_statuses() {
    let status = Arc::new(AtomicUsize::new(0));
    let s = status.clone();
    let http = FakeHttp::new(move |_| Reply::status(s.load(Ordering::SeqCst) as u16));
    let client = fake_authorized(&http, google());
    let message = |code: usize, allowed: &[u16]| {
        status.store(code, Ordering::SeqCst);
        client
            .send(
                HttpRequest::new("GET", "https://www.googleapis.com/x"),
                allowed,
            )
            .map(|r| r.status.to_string())
            .unwrap_or_else(|e| e.to_string())
    };
    assert_eq!(message(404, &[404]), "404");
    assert_eq!(
        message(403, &[]),
        "Sync folder error: Google Drive refused access. Sign in again in Settings → Sync."
    );
    assert!(message(429, &[]).contains("slow down"));
    assert!(message(507, &[]).contains("storage is full"));
    assert!(message(500, &[]).contains("HTTP status 500"));
}

#[test]
fn redirect_lines_parse() {
    assert_eq!(
        LoopbackReceiver::parse("GET /?code=abc&state=xyz HTTP/1.1"),
        Some(Redirect::Code {
            code: "abc".into(),
            state: "xyz".into()
        })
    );
    assert_eq!(
        LoopbackReceiver::parse("GET /?error=access_denied&state=xyz HTTP/1.1"),
        Some(Redirect::Error {
            error: "access_denied".into(),
            state: "xyz".into()
        })
    );
    assert_eq!(
        LoopbackReceiver::parse("GET /?error=access_denied HTTP/1.1"),
        None
    );
    assert_eq!(LoopbackReceiver::parse("GET /favicon.ico HTTP/1.1"), None);
    assert_eq!(
        LoopbackReceiver::parse("POST /?code=a&state=b HTTP/1.1"),
        None
    );
}

/// A plain HTTP GET to the loopback listener, as a browser following the redirect would send.
fn get(redirect: &str, path: &str) -> String {
    let addr = redirect.trim_start_matches("http://");
    let mut s = TcpStream::connect(addr).unwrap();
    // Written in two pieces on purpose: the receiver must wait for the whole request line.
    s.write_all(b"GET ").unwrap();
    std::thread::sleep(Duration::from_millis(20));
    write!(s, "{path} HTTP/1.1\r\nHost: {addr}\r\n\r\n").unwrap();
    let mut out = String::new();
    let _ = s.read_to_string(&mut out);
    out
}

/// Real listener on 127.0.0.1: a wrong state is ignored, the matching redirect delivers the code.
#[test]
fn loopback_receiver_delivers_the_matching_code() {
    let receiver = LoopbackReceiver::start().unwrap();
    let redirect = receiver.redirect_uri();
    assert!(redirect.starts_with("http://127.0.0.1:"));
    let r = redirect.clone();
    let browser = std::thread::spawn(move || {
        let ignored = get(&r, "/?code=evil&state=bad");
        let done = get(&r, "/?code=abc&state=good");
        (ignored, done)
    });
    assert_eq!(
        receiver.code("good", Duration::from_secs(10)).unwrap(),
        "abc"
    );
    let (ignored, done) = browser.join().unwrap();
    assert!(ignored.starts_with("HTTP/1.1 200") && ignored.contains("waiting for the sign-in"));
    assert!(done.contains("Signed in."));
}

#[test]
fn loopback_receiver_reports_denial_timeout_and_cancel() {
    let receiver = LoopbackReceiver::start().unwrap();
    let r = receiver.redirect_uri();
    let browser = std::thread::spawn(move || {
        // Another local user can reach the port but doesn't know the state: neither request ends the sign-in.
        let stray = get(&r, "/?error=access_denied");
        let wrong = get(&r, "/?error=access_denied&state=bad");
        get(&r, "/?error=access_denied&state=s");
        (stray, wrong)
    });
    assert_eq!(
        receiver.code("s", Duration::from_secs(10)).unwrap_err(),
        SyncError::Transport("sign-in was cancelled".into())
    );
    let (stray, wrong) = browser.join().unwrap();
    assert!(stray.contains("waiting for the sign-in") && wrong.contains("waiting for the sign-in"));

    let receiver = LoopbackReceiver::start().unwrap();
    assert_eq!(
        receiver.code("s", Duration::from_millis(50)).unwrap_err(),
        SyncError::Transport("the sign-in timed out".into())
    );

    let receiver = Arc::new(LoopbackReceiver::start().unwrap());
    let r = receiver.clone();
    let canceller = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(50));
        r.cancel();
    });
    assert_eq!(
        receiver.code("s", Duration::from_secs(30)).unwrap_err(),
        SyncError::Transport("sign-in was cancelled".into())
    );
    canceller.join().unwrap();
}

#[test]
fn sign_in_opens_the_browser_exchanges_the_code_and_saves_credentials() {
    let http = FakeHttp::new(|r| {
        assert_eq!(host(&r.url), "oauth2.googleapis.com");
        Reply::json(json!({"access_token": "at", "expires_in": 3600, "refresh_token": "rt"}))
    });
    let store = Arc::new(InMemoryCredentialStore::new());
    let receiver = LoopbackReceiver::start().unwrap();
    let provider = CloudProvider::google("cid", Some("sec"));
    let (creds, tokens) = CloudSignIn::sign_in(
        &provider,
        http.clone(),
        store.clone(),
        &receiver,
        Duration::from_secs(10),
        |url| {
            // The injected "browser": follow the redirect with the state from the authorize URL.
            let q = query(url);
            let (redirect, state) = (q["redirect_uri"].clone(), q["state"].clone());
            std::thread::spawn(move || get(&redirect, &format!("/?code=the-code&state={state}")));
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(creds.account, "Google Drive"); // no ID token: the provider name
    assert_eq!(
        store.load(CloudProviderKind::GoogleDrive).unwrap(),
        Some(creds)
    );
    assert_eq!(tokens.access_token(false).unwrap(), "at"); // ready, no extra refresh
    let body = String::from_utf8(http.requests()[0].body.clone()).unwrap();
    assert!(body.contains("code=the-code") && body.contains("client_secret=sec"));
    assert_eq!(http.requests().len(), 1);
    CloudSignIn::sign_out(CloudProviderKind::GoogleDrive, &*store).unwrap();
    assert_eq!(store.load(CloudProviderKind::GoogleDrive).unwrap(), None);
}

#[test]
fn providers_are_configured_only_with_client_ids() {
    assert!(CloudProvider::configured_from(None, Some("s"), Some("  ")).is_empty());
    let found = CloudProvider::configured_from(Some(" g "), Some(""), Some("m"));
    assert_eq!(found.len(), 2);
    assert!(found[0].kind == CloudProviderKind::GoogleDrive && found[0].client_id == "g");
    assert_eq!(found[0].client_secret, None);
    assert_eq!(found[1], CloudProvider::microsoft("m"));
    // This test build carries no client IDs unless the environment set them at compile time.
    assert_eq!(
        CloudProvider::sign_in_available(),
        option_env!("KEYLOOM_GOOGLE_CLIENT_ID").is_some_and(|v| !v.trim().is_empty())
            || option_env!("KEYLOOM_MICROSOFT_CLIENT_ID").is_some_and(|v| !v.trim().is_empty())
    );
    assert_eq!(
        CloudProviderKind::parse("oneDrive"),
        Some(CloudProviderKind::OneDrive)
    );
}

#[test]
fn file_credential_store_is_owner_only_and_never_prints_tokens() {
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().unwrap();
    let paths =
        keyloom_core::Paths::from_env(|k| (k == "KEYLOOM_HOME").then(|| home.path().to_path_buf()));
    let files = FileCredentialStore::in_secrets(&paths);
    assert!(!files.exists());
    let (_, backend) = {
        let c = CloudCredentials {
            refresh_token: "secret-refresh".into(),
            account: "a@example.com".into(),
        };
        assert!(!format!("{c:?}").contains("secret-refresh"));
        files.save(&c, CloudProviderKind::OneDrive).unwrap();
        assert_eq!(files.load(CloudProviderKind::OneDrive).unwrap(), Some(c));
        assert_eq!(files.load(CloudProviderKind::GoogleDrive).unwrap(), None);
        system_credential_store(&paths) // an existing file wins; the Secret Service isn't contacted
    };
    assert_eq!(backend, KeyStoreBackend::File);
    let file = paths.secrets().join("cloud-oneDrive.json");
    assert_eq!(
        std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
        0o600
    );
    std::fs::write(&file, "garbage").unwrap();
    assert_eq!(
        files.load(CloudProviderKind::OneDrive).unwrap_err(),
        SyncError::Malformed("stored sign-in".into())
    );
    files.delete(CloudProviderKind::OneDrive).unwrap();
    files.delete(CloudProviderKind::OneDrive).unwrap();
    assert!(!files.exists());
}

#[test]
fn form_bodies_and_links_are_strict() {
    use crate::http::{form_body, is_https_on};
    assert_eq!(
        form_body(&[("a b", "x+y&z=é~")]),
        "a%20b=x%2By%26z%3D%C3%A9~"
    );
    assert!(is_https_on(
        "https://graph.microsoft.com/v1.0/x",
        "graph.microsoft.com",
        false
    ));
    assert!(!is_https_on(
        "http://graph.microsoft.com/x",
        "graph.microsoft.com",
        false
    ));
    assert!(!is_https_on(
        "https://a.graph.microsoft.com/x",
        "graph.microsoft.com",
        false
    ));
    assert!(is_https_on(
        "https://www.googleapis.com/u",
        "googleapis.com",
        true
    ));
    assert!(!is_https_on(
        "https://googleapis.com@evil.example/u",
        "googleapis.com",
        true
    ));
    assert!(!is_https_on(
        "https://user@www.googleapis.com/u",
        "googleapis.com",
        true
    ));
}

#[test]
fn non_https_requests_are_refused_before_any_network_use() {
    let client = UreqHttpClient::default();
    assert_eq!(
        client
            .send(&HttpRequest::new("GET", "http://127.0.0.1:9/x"))
            .unwrap_err(),
        SyncError::Transport("refusing a non-HTTPS request".into())
    );
}
