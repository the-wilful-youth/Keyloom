//! Signed update manifests, version policy and release discovery (port of `macos/Sources/KeyloomUpdate`, plus the
//! release discovery of `KeyloomAppModel/UpdateChecker.swift` and the Linux manifest extension; see README.md).
//!
//! No networking here: callers pass the bytes (or a fetch closure) in. Trust chain: Ed25519 signature over the exact
//! manifest bytes -> manifest pins each artifact's SHA-256 + size.

mod download;
mod error;
mod manifest;
mod platform;
mod policy;
mod releases;
mod version;

pub use download::UpdateDownload;
pub use error::UpdateError;
pub use manifest::{Artifact, Pinned, UpdateManifest, UpdateVerifier};
pub use platform::{Arch, PackageFormat, command_exists};
pub use policy::{Channel, Decision, UpdatePolicy, UpdateRecord};
pub use releases::{
    ASSET_HOSTS, Asset, CheckError, Found, MANIFEST_ASSET, MAX_MANIFEST_BYTES, MAX_PAGES,
    MAX_SIGNATURE_BYTES, PER_PAGE, RELEASES_API, RELEASES_PAGE, Release, ReleaseError,
    SIGNATURE_ASSET, TAG_PREFIX, asset_url, check, describe, fetch_verified_manifest,
    newest_eligible_release, tag_version,
};
pub use version::SemanticVersion;

/// Keyloom's update-manifest public key file (the same key as the Mac build, `macos/Packaging/update-public-key.txt`;
/// a test keeps the two identical). Compiled in, never read from the environment or the user's files.
pub const BUNDLED_PUBLIC_KEY_FILE: &str = include_str!("../update-public-key.txt");
