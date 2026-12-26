//! CloudSync glue: display names, which providers a build can reach, sign-out. Memory credentials and a fake HTTP
//! client; nothing reaches the network or the Secret Service.

use std::sync::Arc;

use keyloom_appmodel::cloud_sync::CloudSync;
use keyloom_cloud::{
    CloudCredentials, CloudProvider, CloudProviderKind, CredentialStore, HttpClient, HttpRequest,
    HttpResponse, InMemoryCredentialStore,
};
use keyloom_sync::{KeyStoreBackend, SyncError, SyncSettings};

struct NoNetwork;

impl HttpClient for NoNetwork {
    fn send(&self, _: &HttpRequest) -> Result<HttpResponse, SyncError> {
        Err(SyncError::Transport("no network in tests".into()))
    }
}

fn provider_settings(provider: &str, account: Option<&str>) -> SyncSettings {
    let mut s = SyncSettings::new("", true);
    s.provider = Some(provider.into());
    s.account = account.map(str::to_string);
    s
}

fn cloud(providers: Vec<CloudProvider>, store: Arc<InMemoryCredentialStore>) -> CloudSync {
    CloudSync::new(
        store,
        KeyStoreBackend::SecretService,
        Arc::new(NoNetwork),
        providers,
    )
}

#[test]
fn display_names_name_the_provider_and_account() {
    assert_eq!(
        CloudSync::display_name(&provider_settings("googleDrive", Some("a@example.com")))
            .as_deref(),
        Some("Google Drive (a@example.com)")
    );
    assert_eq!(
        CloudSync::display_name(&provider_settings("oneDrive", None)).as_deref(),
        Some("OneDrive")
    );
    assert_eq!(
        CloudSync::display_name(&SyncSettings::new("/tmp/x", true)),
        None
    );
    assert_eq!(
        CloudSync::display_name(&provider_settings("dropbox", None)),
        None
    );
}

#[test]
fn only_configured_providers_get_a_location() {
    let store = Arc::new(InMemoryCredentialStore::new());
    let none = cloud(Vec::new(), store.clone());
    let err = none
        .location(&provider_settings("googleDrive", Some("a")))
        .err()
        .unwrap();
    assert_eq!(
        err,
        SyncError::Transport("this build of Keyloom can't sign in to Google Drive".into())
    );
    let err = none
        .location(&provider_settings("nope", None))
        .err()
        .unwrap();
    assert_eq!(err, SyncError::Transport("unknown sync provider".into()));

    let both = cloud(
        CloudProvider::configured_from(Some("google-id"), None, Some("ms-id")),
        store,
    );
    assert_eq!(both.providers().len(), 2);
    assert!(
        both.location(&provider_settings("googleDrive", Some("a")))
            .is_ok()
    );
    assert!(
        both.location(&provider_settings("oneDrive", Some("a")))
            .is_ok()
    );
}

#[test]
fn sign_out_forgets_the_stored_sign_in() {
    let store = Arc::new(InMemoryCredentialStore::new());
    let c = cloud(
        CloudProvider::configured_from(Some("google-id"), None, None),
        store.clone(),
    );
    let creds = CloudCredentials {
        refresh_token: "refresh".into(),
        account: "a@example.com".into(),
    };
    store.save(&creds, CloudProviderKind::GoogleDrive).unwrap();
    c.sign_out(CloudProviderKind::GoogleDrive).unwrap();
    assert_eq!(store.load(CloudProviderKind::GoogleDrive).unwrap(), None);
}
