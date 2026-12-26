//! Sign-in providers, OAuth 2.0 authorization code + PKCE, credential storage and access tokens (port of
//! `OAuth.swift`). Scopes reach only an app-private folder: Google's `drive.appdata`, Microsoft's
//! `Files.ReadWrite.AppFolder`.

use std::sync::{Arc, Mutex};

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use chrono::{DateTime, Duration, Utc};
use keyloom_core::Paths;
use keyloom_sync::{KeyStoreBackend, SecretFile, SecretServiceItem, SyncError};
use rand::RngCore;
use rand::rngs::OsRng;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::http::{HttpClient, HttpRequest, form_body, url_with_query};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CloudProviderKind {
    GoogleDrive,
    OneDrive,
}

impl CloudProviderKind {
    pub const ALL: [CloudProviderKind; 2] =
        [CloudProviderKind::GoogleDrive, CloudProviderKind::OneDrive];

    /// The Swift raw value (`googleDrive`, `oneDrive`): settings files and secret item accounts use it.
    pub fn as_str(self) -> &'static str {
        match self {
            CloudProviderKind::GoogleDrive => "googleDrive",
            CloudProviderKind::OneDrive => "oneDrive",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == s)
    }
}

/// A sign-in provider: OAuth 2.0 authorization code with PKCE and a loopback redirect (RFC 8252), the flow both
/// Google ("Desktop app" client) and Microsoft ("public client") document for native apps.
#[derive(Debug, Clone)]
pub struct CloudProvider {
    pub kind: CloudProviderKind,
    pub display_name: String,
    pub authorize_url: String,
    pub token_url: String,
    pub client_id: String,
    /// Google issues one to desktop clients; it is not confidential in an installed app (Google's own guidance).
    /// None for Microsoft. Never logged, never put in the browser URL.
    pub client_secret: Option<String>,
    pub scopes: Vec<String>,
    pub(crate) extra_authorize_parameters: Vec<(String, String)>,
}

impl PartialEq for CloudProvider {
    fn eq(&self, other: &Self) -> bool {
        self.kind == other.kind && self.client_id == other.client_id
    }
}

impl Eq for CloudProvider {}

fn strings(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

fn pairs(v: &[(&str, &str)]) -> Vec<(String, String)> {
    v.iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
}

fn non_blank(v: Option<&str>) -> Option<&str> {
    v.map(str::trim).filter(|v| !v.is_empty())
}

impl CloudProvider {
    pub fn google(client_id: &str, client_secret: Option<&str>) -> Self {
        CloudProvider {
            kind: CloudProviderKind::GoogleDrive,
            display_name: "Google Drive".into(),
            authorize_url: "https://accounts.google.com/o/oauth2/v2/auth".into(),
            token_url: "https://oauth2.googleapis.com/token".into(),
            client_id: client_id.into(),
            client_secret: client_secret.map(str::to_string),
            scopes: strings(&[
                "openid",
                "email",
                "https://www.googleapis.com/auth/drive.appdata",
            ]),
            // offline + consent: Google returns a refresh token only then.
            extra_authorize_parameters: pairs(&[("access_type", "offline"), ("prompt", "consent")]),
        }
    }

    pub fn microsoft(client_id: &str) -> Self {
        CloudProvider {
            kind: CloudProviderKind::OneDrive,
            display_name: "OneDrive".into(),
            authorize_url: "https://login.microsoftonline.com/common/oauth2/v2.0/authorize".into(),
            token_url: "https://login.microsoftonline.com/common/oauth2/v2.0/token".into(),
            client_id: client_id.into(),
            client_secret: None,
            scopes: strings(&[
                "offline_access",
                "openid",
                "email",
                "Files.ReadWrite.AppFolder",
            ]),
            extra_authorize_parameters: pairs(&[
                ("response_mode", "query"),
                ("prompt", "select_account"),
            ]),
        }
    }

    /// The providers this build is configured for: client IDs from the build environment (`KEYLOOM_GOOGLE_CLIENT_ID`,
    /// `KEYLOOM_GOOGLE_CLIENT_SECRET`, `KEYLOOM_MICROSOFT_CLIENT_ID`, read at compile time). Empty: sign-in isn't
    /// offered. They must be the Mac build's IDs: the app folders belong to the client registration.
    pub fn configured() -> Vec<CloudProvider> {
        Self::configured_from(
            option_env!("KEYLOOM_GOOGLE_CLIENT_ID"),
            option_env!("KEYLOOM_GOOGLE_CLIENT_SECRET"),
            option_env!("KEYLOOM_MICROSOFT_CLIENT_ID"),
        )
    }

    /// `configured()` with explicit values (blank counts as missing).
    pub fn configured_from(
        google_id: Option<&str>,
        google_secret: Option<&str>,
        microsoft_id: Option<&str>,
    ) -> Vec<CloudProvider> {
        let mut found = Vec::new();
        if let Some(id) = non_blank(google_id) {
            found.push(Self::google(id, non_blank(google_secret)));
        }
        if let Some(id) = non_blank(microsoft_id) {
            found.push(Self::microsoft(id));
        }
        found
    }

    /// Whether this build can offer sign-in sync at all.
    pub fn sign_in_available() -> bool {
        !Self::configured().is_empty()
    }
}

/// What a sign-in returns and what the secret store keeps. The access token is never stored.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudCredentials {
    pub refresh_token: String,
    /// The account's email (from the ID token), shown in Settings. Display only, never used for access decisions.
    pub account: String,
}

impl std::fmt::Debug for CloudCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "CloudCredentials(account: {})", self.account) // never the token
    }
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    expires_in: Option<f64>,
    refresh_token: Option<String>,
    id_token: Option<String>,
}

/// PKCE (RFC 7636, S256) and state for one sign-in attempt.
#[derive(Clone)]
pub struct OAuthRequest {
    pub verifier: String,
    pub state: String,
    pub redirect_uri: String,
}

impl std::fmt::Debug for OAuthRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "OAuthRequest(redirect: {})", self.redirect_uri)
    }
}

impl OAuthRequest {
    pub fn new(redirect_uri: &str) -> Self {
        Self::with_values(&random_url_safe(32), &random_url_safe(16), redirect_uri)
    }

    /// Fixed values, for the RFC 7636 test vector.
    pub(crate) fn with_values(verifier: &str, state: &str, redirect_uri: &str) -> Self {
        OAuthRequest {
            verifier: verifier.into(),
            state: state.into(),
            redirect_uri: redirect_uri.into(),
        }
    }

    pub fn challenge(&self) -> String {
        URL_SAFE_NO_PAD.encode(Sha256::digest(self.verifier.as_bytes()))
    }

    /// Every value is percent-encoded (so `+` is never read as a space). The client secret never goes here.
    pub fn authorize_url(&self, p: &CloudProvider) -> String {
        let scope = p.scopes.join(" ");
        let challenge = self.challenge();
        let mut query: Vec<(&str, &str)> = vec![
            ("client_id", &p.client_id),
            ("redirect_uri", &self.redirect_uri),
            ("response_type", "code"),
            ("scope", &scope),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
            ("state", &self.state),
        ];
        query.extend(
            p.extra_authorize_parameters
                .iter()
                .map(|(a, b)| (a.as_str(), b.as_str())),
        );
        url_with_query(&p.authorize_url, &query)
    }
}

pub(crate) fn random_url_safe(bytes: usize) -> String {
    let mut buffer = vec![0u8; bytes];
    OsRng.fill_bytes(&mut buffer);
    URL_SAFE_NO_PAD.encode(buffer)
}

pub struct OAuth;

impl OAuth {
    /// Exchanges the authorization code. Fails unless the provider returned a refresh token.
    pub fn exchange(
        code: &str,
        request: &OAuthRequest,
        p: &CloudProvider,
        http: &dyn HttpClient,
    ) -> Result<(CloudCredentials, String, DateTime<Utc>), SyncError> {
        let scope = p.scopes.join(" ");
        let mut fields = vec![
            ("client_id", p.client_id.as_str()),
            ("code", code),
            ("code_verifier", request.verifier.as_str()),
            ("grant_type", "authorization_code"),
            ("redirect_uri", request.redirect_uri.as_str()),
        ];
        if let Some(secret) = &p.client_secret {
            fields.push(("client_secret", secret));
        }
        if p.kind == CloudProviderKind::OneDrive {
            fields.push(("scope", &scope));
        }
        let t = Self::post(&fields, &p.token_url, http)?;
        let Some(refresh) = t.refresh_token else {
            return Err(SyncError::Transport(format!(
                "{} didn't grant offline access",
                p.display_name
            )));
        };
        let account = t
            .id_token
            .as_deref()
            .and_then(email_from_id_token)
            .unwrap_or_else(|| p.display_name.clone());
        Ok((
            CloudCredentials {
                refresh_token: refresh,
                account,
            },
            t.access_token,
            expiry(t.expires_in),
        ))
    }

    /// A fresh access token; Microsoft may also rotate the refresh token (returned when it does).
    pub fn refresh(
        refresh_token: &str,
        p: &CloudProvider,
        http: &dyn HttpClient,
    ) -> Result<(String, DateTime<Utc>, Option<String>), SyncError> {
        let scope = p.scopes.join(" ");
        let mut fields = vec![
            ("client_id", p.client_id.as_str()),
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token),
        ];
        if let Some(secret) = &p.client_secret {
            fields.push(("client_secret", secret));
        }
        if p.kind == CloudProviderKind::OneDrive {
            fields.push(("scope", &scope));
        }
        let t = Self::post(&fields, &p.token_url, http)?;
        Ok((t.access_token, expiry(t.expires_in), t.refresh_token))
    }

    fn post(
        fields: &[(&str, &str)],
        url: &str,
        http: &dyn HttpClient,
    ) -> Result<TokenResponse, SyncError> {
        let request = HttpRequest::new("POST", url).with_body(
            form_body(fields).into_bytes(),
            "application/x-www-form-urlencoded",
        );
        let response = http.send(&request)?;
        match response.status {
            200 => {}
            400 | 401 => {
                return Err(SyncError::Transport(
                    "the sign-in has expired or was revoked. Sign in again in Settings → Sync"
                        .into(),
                ));
            }
            s => {
                return Err(SyncError::Transport(format!(
                    "sign-in failed with HTTP status {s}"
                )));
            }
        }
        serde_json::from_slice::<TokenResponse>(&response.body)
            .ok()
            .filter(|t| !t.access_token.is_empty())
            .ok_or_else(|| SyncError::Transport("the sign-in answer couldn't be read".into()))
    }
}

fn expiry(expires_in: Option<f64>) -> DateTime<Utc> {
    let secs = expires_in
        .filter(|s| s.is_finite())
        .unwrap_or(3600.0)
        .clamp(0.0, 1e9);
    Utc::now() + Duration::milliseconds((secs * 1000.0) as i64)
}

/// The `email` (Google, Microsoft) or `preferred_username` (Microsoft work accounts) claim. The ID token arrives over
/// TLS straight from the token endpoint and is used for display only, so its signature isn't checked.
pub(crate) fn email_from_id_token(token: &str) -> Option<String> {
    let payload = token.split('.').nth(1)?;
    let mut b64 = payload.replace('-', "+").replace('_', "/");
    b64.push_str(&"=".repeat((4 - b64.len() % 4) % 4));
    let data = STANDARD.decode(b64).ok()?;
    let claims: serde_json::Value = serde_json::from_slice(&data).ok()?;
    claims
        .get("email")
        .and_then(|v| v.as_str())
        .or_else(|| claims.get("preferred_username").and_then(|v| v.as_str()))
        .map(str::to_string)
}

// MARK: Credential stores

/// Where sign-in credentials live: the Secret Service (file fallback); tests use memory.
pub trait CredentialStore: Send + Sync {
    fn load(&self, kind: CloudProviderKind) -> Result<Option<CloudCredentials>, SyncError>;
    fn save(
        &self,
        credentials: &CloudCredentials,
        kind: CloudProviderKind,
    ) -> Result<(), SyncError>;
    fn delete(&self, kind: CloudProviderKind) -> Result<(), SyncError>;
}

fn decode_credentials(data: &[u8]) -> Result<CloudCredentials, SyncError> {
    serde_json::from_slice(data).map_err(|_| SyncError::Malformed("stored sign-in".into()))
}

fn encode_credentials(c: &CloudCredentials) -> Result<Vec<u8>, SyncError> {
    serde_json::to_vec(c).map_err(|e| SyncError::KeyStore(e.to_string()))
}

#[derive(Default)]
pub struct InMemoryCredentialStore {
    items: Mutex<Vec<(CloudProviderKind, CloudCredentials)>>,
}

impl InMemoryCredentialStore {
    pub fn new() -> Self {
        Self::default()
    }

    fn items(&self) -> std::sync::MutexGuard<'_, Vec<(CloudProviderKind, CloudCredentials)>> {
        self.items.lock().unwrap_or_else(|p| p.into_inner())
    }
}

impl CredentialStore for InMemoryCredentialStore {
    fn load(&self, kind: CloudProviderKind) -> Result<Option<CloudCredentials>, SyncError> {
        Ok(self
            .items()
            .iter()
            .find(|i| i.0 == kind)
            .map(|i| i.1.clone()))
    }
    fn save(&self, c: &CloudCredentials, kind: CloudProviderKind) -> Result<(), SyncError> {
        let mut items = self.items();
        items.retain(|i| i.0 != kind);
        items.push((kind, c.clone()));
        Ok(())
    }
    fn delete(&self, kind: CloudProviderKind) -> Result<(), SyncError> {
        self.items().retain(|i| i.0 != kind);
        Ok(())
    }
}

/// One Secret Service item per provider: service `com.keyloom.cloud`, account = the provider kind (the macOS
/// Keychain item's service and account). Not exercised by tests (they never touch the real service).
pub struct SecretServiceCredentialStore;

impl SecretServiceCredentialStore {
    pub const SERVICE: &'static str = "com.keyloom.cloud";

    fn item(kind: CloudProviderKind) -> SecretServiceItem {
        let label = match kind {
            CloudProviderKind::GoogleDrive => "Keyloom sign-in (Google Drive)",
            CloudProviderKind::OneDrive => "Keyloom sign-in (OneDrive)",
        };
        SecretServiceItem::new(Self::SERVICE, kind.as_str(), label)
    }
}

impl CredentialStore for SecretServiceCredentialStore {
    fn load(&self, kind: CloudProviderKind) -> Result<Option<CloudCredentials>, SyncError> {
        Self::item(kind)
            .load()?
            .map(|d| decode_credentials(&d))
            .transpose()
    }
    fn save(&self, c: &CloudCredentials, kind: CloudProviderKind) -> Result<(), SyncError> {
        Self::item(kind).save(&encode_credentials(c)?)
    }
    fn delete(&self, kind: CloudProviderKind) -> Result<(), SyncError> {
        Self::item(kind).delete()
    }
}

/// Fallback without a Secret Service: `secrets/cloud-<kind>.json`, 0600 in a 0700 directory (Settings warns).
pub struct FileCredentialStore {
    dir: std::path::PathBuf,
}

impl FileCredentialStore {
    const MAX_BYTES: u64 = 65_536;

    pub fn new(dir: impl Into<std::path::PathBuf>) -> Self {
        FileCredentialStore { dir: dir.into() }
    }

    pub fn in_secrets(paths: &Paths) -> Self {
        Self::new(paths.secrets())
    }

    pub fn file(&self, kind: CloudProviderKind) -> SecretFile {
        SecretFile::new(
            self.dir.join(format!("cloud-{}.json", kind.as_str())),
            Self::MAX_BYTES,
        )
    }

    pub fn exists(&self) -> bool {
        CloudProviderKind::ALL
            .iter()
            .any(|k| self.file(*k).exists())
    }
}

impl CredentialStore for FileCredentialStore {
    fn load(&self, kind: CloudProviderKind) -> Result<Option<CloudCredentials>, SyncError> {
        self.file(kind)
            .load()?
            .map(|d| decode_credentials(&d))
            .transpose()
    }
    fn save(&self, c: &CloudCredentials, kind: CloudProviderKind) -> Result<(), SyncError> {
        self.file(kind).save(&encode_credentials(c)?)
    }
    fn delete(&self, kind: CloudProviderKind) -> Result<(), SyncError> {
        self.file(kind).delete()
    }
}

/// The store the app uses, chosen like `keyloom_sync::system_key_store`: existing secrets files keep being used,
/// else the Secret Service when it answers, else files.
pub fn system_credential_store(paths: &Paths) -> (Box<dyn CredentialStore>, KeyStoreBackend) {
    let files = FileCredentialStore::in_secrets(paths);
    if !files.exists() && SecretServiceItem::is_available() {
        return (
            Box::new(SecretServiceCredentialStore),
            KeyStoreBackend::SecretService,
        );
    }
    (Box::new(files), KeyStoreBackend::File)
}

// MARK: Access tokens

type Clock = Box<dyn Fn() -> DateTime<Utc> + Send + Sync>;

/// Hands out access tokens, refreshing from the stored refresh token when the current one is (nearly) expired.
/// Thread-safe; the access token lives in memory only.
pub struct AccessTokenProvider {
    provider: CloudProvider,
    store: Arc<dyn CredentialStore>,
    http: Arc<dyn HttpClient>,
    now: Clock,
    current: Mutex<Option<(String, DateTime<Utc>)>>,
}

impl AccessTokenProvider {
    pub fn new(
        provider: CloudProvider,
        store: Arc<dyn CredentialStore>,
        http: Arc<dyn HttpClient>,
        initial: Option<(String, DateTime<Utc>)>,
    ) -> Self {
        AccessTokenProvider {
            provider,
            store,
            http,
            now: Box::new(Utc::now),
            current: Mutex::new(initial),
        }
    }

    pub fn with_clock(mut self, now: impl Fn() -> DateTime<Utc> + Send + Sync + 'static) -> Self {
        self.now = Box::new(now);
        self
    }

    pub fn provider(&self) -> &CloudProvider {
        &self.provider
    }

    pub fn access_token(&self, force_refresh: bool) -> Result<String, SyncError> {
        let mut current = self.current.lock().unwrap_or_else(|p| p.into_inner());
        if !force_refresh {
            if let Some((token, expires)) = current.as_ref() {
                if *expires - (self.now)() > Duration::seconds(60) {
                    return Ok(token.clone());
                }
            }
        }
        let Some(mut creds) = self.store.load(self.provider.kind)? else {
            return Err(SyncError::Transport(format!(
                "not signed in to {}. Sign in again in Settings → Sync",
                self.provider.display_name
            )));
        };
        let (token, expires, rotated) =
            OAuth::refresh(&creds.refresh_token, &self.provider, &*self.http)?;
        if let Some(rotated) = rotated {
            if rotated != creds.refresh_token {
                creds.refresh_token = rotated;
                self.store.save(&creds, self.provider.kind)?;
            }
        }
        *current = Some((token.clone(), expires));
        Ok(token)
    }
}
