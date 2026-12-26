//! Sign-in sync glue (port of `CloudSync.swift`): which providers this build offers, where the sign-in credentials
//! live, and the transport for a provider `sync.json`. One access-token provider per account is shared by every run
//! and the poller, so each sync doesn't spend a refresh.
//!
//! Threading: everything here blocks (HTTP, the browser redirect). The GTK layer calls `CloudSync::begin_sign_in`,
//! which runs the sign-in on a worker thread and delivers the result on a channel (plus the waker, so the main loop
//! can poll it); `SignInHandle::cancel` ends a waiting sign-in from the main thread. Transports are only created and
//! used on the sync worker (`SyncCoordinator`).

use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use keyloom_cloud::{
    AccessTokenProvider, AuthorizedClient, CloudCredentials, CloudProvider, CloudProviderKind,
    CloudSignIn, CredentialStore, GoogleDriveTransport, HttpClient, InMemoryCredentialStore,
    LoopbackReceiver, OneDriveTransport, UreqHttpClient, open_in_browser, system_credential_store,
};
use keyloom_core::Paths;
use keyloom_storage::TestIsolation;
use keyloom_sync::{KeyStoreBackend, SyncError, SyncKeyFileStorage, SyncSettings, SyncTransport};

use crate::sync_coordinator::Waker;

/// A sync location: moves the encrypted files and holds the group's locked key file (a folder, a Drive app folder, a
/// OneDrive app folder). Swift: `any SyncKeyFileStorage & SyncTransport`.
pub trait SyncLocation: SyncTransport + SyncKeyFileStorage {}

impl<T: SyncTransport + SyncKeyFileStorage + ?Sized> SyncLocation for T {}

/// A location as the engine's `Arc<dyn SyncTransport>` (forwarding, because trait upcasting needs Rust 1.86 and the
/// workspace supports 1.85).
pub(crate) fn into_transport(location: Box<dyn SyncLocation>) -> Arc<dyn SyncTransport> {
    struct Forward(Box<dyn SyncLocation>);
    impl SyncTransport for Forward {
        fn device_ids(&self) -> Result<Vec<String>, SyncError> {
            self.0.device_ids()
        }
        fn read_manifest(&self, device_id: &str) -> Result<Option<Vec<u8>>, SyncError> {
            self.0.read_manifest(device_id)
        }
        fn write_manifest(&self, data: &[u8], device_id: &str) -> Result<(), SyncError> {
            self.0.write_manifest(data, device_id)
        }
        fn bundle_sequences(&self, device_id: &str) -> Result<Vec<i64>, SyncError> {
            self.0.bundle_sequences(device_id)
        }
        fn read_bundle(
            &self,
            device_id: &str,
            sequence: i64,
        ) -> Result<Option<Vec<u8>>, SyncError> {
            self.0.read_bundle(device_id, sequence)
        }
        fn write_bundle(
            &self,
            data: &[u8],
            device_id: &str,
            sequence: i64,
        ) -> Result<(), SyncError> {
            self.0.write_bundle(data, device_id, sequence)
        }
        fn start_watching(&self, on_change: keyloom_sync::ChangeHandler) -> Result<(), SyncError> {
            self.0.start_watching(on_change)
        }
        fn stop_watching(&self) {
            self.0.stop_watching()
        }
        fn key_file_storage(&self) -> Option<&dyn SyncKeyFileStorage> {
            self.0.key_file_storage()
        }
    }
    Arc::new(Forward(location))
}

/// Sign-in providers, credentials and transports. `CloudSync::shared()` is the app's instance; tests build their own
/// with `new` (memory credentials, fake HTTP).
pub struct CloudSync {
    credentials: Arc<dyn CredentialStore>,
    backend: KeyStoreBackend,
    http: Arc<dyn HttpClient>,
    providers: Vec<CloudProvider>,
    poll_interval: Duration,
    tokens: Mutex<HashMap<CloudProviderKind, Arc<AccessTokenProvider>>>,
}

/// A sign-in running on a worker thread.
pub struct SignInHandle {
    receiver: Arc<LoopbackReceiver>,
    /// Exactly one result: the credentials (already saved) or why the sign-in ended.
    pub result: Receiver<Result<CloudCredentials, SyncError>>,
}

impl SignInHandle {
    /// Ends a waiting sign-in with "sign-in was cancelled" (the browser tab may stay open).
    pub fn cancel(&self) {
        self.receiver.cancel();
    }
}

impl CloudSync {
    pub const POLL_INTERVAL: Duration = Duration::from_secs(30);

    /// The app's instance: providers configured in this build, the Secret Service (file fallback) for credentials.
    /// A test-isolated process keeps credentials in memory: the real Secret Service item is never read or written.
    pub fn shared() -> &'static CloudSync {
        static SHARED: OnceLock<CloudSync> = OnceLock::new();
        SHARED.get_or_init(|| {
            let (credentials, backend): (Arc<dyn CredentialStore>, _) =
                if TestIsolation::is_active() {
                    (
                        Arc::new(InMemoryCredentialStore::new()),
                        KeyStoreBackend::SecretService,
                    )
                } else {
                    let (store, backend) = system_credential_store(&Paths::resolve());
                    (Arc::from(store), backend)
                };
            CloudSync::new(
                credentials,
                backend,
                Arc::new(UreqHttpClient::default()),
                CloudProvider::configured(),
            )
        })
    }

    pub fn new(
        credentials: Arc<dyn CredentialStore>,
        backend: KeyStoreBackend,
        http: Arc<dyn HttpClient>,
        providers: Vec<CloudProvider>,
    ) -> Self {
        CloudSync {
            credentials,
            backend,
            http,
            providers,
            poll_interval: Self::POLL_INTERVAL,
            tokens: Mutex::new(HashMap::new()),
        }
    }

    /// Providers with a client ID in this build (empty: sign-in sync is hidden).
    pub fn providers(&self) -> &[CloudProvider] {
        &self.providers
    }

    /// `File`: no Secret Service answered, so sign-ins are kept in a 0600 file; Settings → Sync shows a warning.
    pub fn credential_backend(&self) -> KeyStoreBackend {
        self.backend
    }

    fn token_cache(
        &self,
    ) -> std::sync::MutexGuard<'_, HashMap<CloudProviderKind, Arc<AccessTokenProvider>>> {
        self.tokens.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Browser sign-in, blocking (up to `CloudSignIn::DEFAULT_TIMEOUT`); keeps the fresh access token for the first
    /// sync. `open` shows the provider's page (normally `open_in_browser`).
    pub fn sign_in(
        &self,
        provider: &CloudProvider,
        receiver: &LoopbackReceiver,
        open: impl FnOnce(&str) -> Result<(), SyncError>,
    ) -> Result<CloudCredentials, SyncError> {
        let (creds, tokens) = CloudSignIn::sign_in(
            provider,
            self.http.clone(),
            self.credentials.clone(),
            receiver,
            CloudSignIn::DEFAULT_TIMEOUT,
            open,
        )?;
        self.token_cache().insert(provider.kind, Arc::new(tokens));
        Ok(creds)
    }

    /// `sign_in` on a worker thread with the default browser; `waker` is called once the result is ready.
    pub fn begin_sign_in(
        &'static self,
        provider: CloudProvider,
        waker: Waker,
    ) -> Result<SignInHandle, SyncError> {
        let receiver = Arc::new(LoopbackReceiver::start()?);
        let (tx, rx) = mpsc::channel();
        let listening = receiver.clone();
        std::thread::Builder::new()
            .name("keyloom-sign-in".into())
            .spawn(move || {
                let _ = tx.send(self.sign_in(&provider, &listening, open_in_browser));
                waker();
            })
            .map_err(|e| SyncError::Transport(e.to_string()))?;
        Ok(SignInHandle {
            receiver,
            result: rx,
        })
    }

    /// Forgets the sign-in on this computer (the provider-side grant stays until removed in the account settings).
    pub fn sign_out(&self, kind: CloudProviderKind) -> Result<(), SyncError> {
        self.token_cache().remove(&kind);
        CloudSignIn::sign_out(kind, &*self.credentials)
    }

    fn client(
        &self,
        settings: &SyncSettings,
    ) -> Result<(CloudProviderKind, AuthorizedClient), SyncError> {
        let Some(kind) = settings
            .provider
            .as_deref()
            .and_then(CloudProviderKind::parse)
        else {
            return Err(SyncError::Transport("unknown sync provider".into()));
        };
        let Some(provider) = self.providers.iter().find(|p| p.kind == kind) else {
            return Err(SyncError::Transport(format!(
                "this build of Keyloom can't sign in to {}",
                provider_name(kind)
            )));
        };
        let tokens = self
            .token_cache()
            .entry(kind)
            .or_insert_with(|| {
                Arc::new(AccessTokenProvider::new(
                    provider.clone(),
                    self.credentials.clone(),
                    self.http.clone(),
                    None,
                ))
            })
            .clone();
        Ok((
            kind,
            AuthorizedClient::new(self.http.clone(), tokens, provider.display_name.clone()),
        ))
    }

    /// The provider's app folder as a sync location (transport + key file), for the engine, setup and the poller.
    pub fn location(&self, settings: &SyncSettings) -> Result<Box<dyn SyncLocation>, SyncError> {
        let (kind, client) = self.client(settings)?;
        let max = keyloom_sync::SyncLimits::default().max_envelope_bytes;
        Ok(match kind {
            CloudProviderKind::GoogleDrive => Box::new(GoogleDriveTransport::with_options(
                client,
                self.poll_interval,
                max,
            )),
            CloudProviderKind::OneDrive => Box::new(OneDriveTransport::with_options(
                client,
                self.poll_interval,
                max,
            )),
        })
    }

    /// "Google Drive (a@example.com)" for Settings and the sidebar; None for folder sync.
    pub fn display_name(settings: &SyncSettings) -> Option<String> {
        let kind = settings
            .provider
            .as_deref()
            .and_then(CloudProviderKind::parse)?;
        let name = provider_name(kind);
        Some(match &settings.account {
            Some(account) => format!("{name} ({account})"),
            None => name.to_string(),
        })
    }
}

fn provider_name(kind: CloudProviderKind) -> &'static str {
    match kind {
        CloudProviderKind::OneDrive => "OneDrive",
        CloudProviderKind::GoogleDrive => "Google Drive",
    }
}
