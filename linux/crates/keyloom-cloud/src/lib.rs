//! OAuth 2.0 + PKCE sign-in and Google Drive / OneDrive transports (port of `macos/Sources/KeyloomCloud`).
//!
//! Both transports implement `keyloom_sync::SyncTransport` and `SyncKeyFileStorage` and only ever see encrypted
//! files. HTTP goes through the injectable `HttpClient` (`UreqHttpClient`: ureq + rustls); refresh tokens live in the
//! Secret Service (file fallback), access tokens in memory only. Sign-in is offered only when the build carries
//! client IDs (`CloudProvider::configured`).

mod google_drive;
mod http;
mod oauth;
mod onedrive;
mod poller;
mod signin;
mod watch;

pub use google_drive::GoogleDriveTransport;
pub use http::{AuthorizedClient, HttpClient, HttpRequest, HttpResponse, UreqHttpClient};
pub use oauth::{
    AccessTokenProvider, CloudCredentials, CloudProvider, CloudProviderKind, CredentialStore,
    FileCredentialStore, InMemoryCredentialStore, OAuth, OAuthRequest,
    SecretServiceCredentialStore, system_credential_store,
};
pub use onedrive::OneDriveTransport;
pub use signin::{CloudSignIn, LoopbackReceiver, Redirect, open_in_browser};

#[cfg(test)]
mod tests;
