//! Release discovery through the GitHub REST API (port of the discovery half of `UpdateChecker.swift`), reading only
//! Linux releases (`linux-vX.Y.Z` tags). Network access goes through the caller's fetch closure.

use crate::{
    Channel, Decision, SemanticVersion, UpdateError, UpdateManifest, UpdatePolicy, UpdateRecord,
    UpdateVerifier,
};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use std::collections::BTreeMap;
use url::Url;

pub const RELEASES_PAGE: &str = "https://github.com/the-wilful-youth/Keyloom/releases";
/// Releases are discovered through the API because `releases/latest` never resolves to a GitHub pre-release.
pub const RELEASES_API: &str = "https://api.github.com/repos/the-wilful-youth/Keyloom/releases";
pub const PER_PAGE: usize = 30;
pub const MAX_PAGES: usize = 5;
/// Exact asset names on every release.
pub const MANIFEST_ASSET: &str = "manifest.json";
pub const SIGNATURE_ASSET: &str = "manifest.json.sig";
/// Hosts allowed for the (unsigned) asset URLs the API returns. The manifest is then signature-checked anyway.
pub const ASSET_HOSTS: [&str; 2] = ["github.com", "objects.githubusercontent.com"];
/// Linux releases are tagged `linux-v<version>`; the Mac's `v<version>` tags are never considered.
pub const TAG_PREFIX: &str = "linux-v";
/// Cap for each release-list page and for the manifest.
pub const MAX_MANIFEST_BYTES: usize = 1 << 20;
pub const MAX_SIGNATURE_BYTES: usize = 4096;

/// Release discovery failures (the signed-manifest failures stay `UpdateError`).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ReleaseError {
    /// Non-200 answer; 403/429 is GitHub's rate limit.
    #[error("HTTP status {0}")]
    Http(u16),
    /// No answer at all (DNS, TLS, connection). Linux addition: the fetcher reports it here.
    #[error("{0}")]
    Transport(String),
    #[error("malformed release list")]
    MalformedReleaseList,
    /// The newest eligible release lacks manifest.json or manifest.json.sig.
    #[error("release {0} is incomplete")]
    Incomplete(String),
    #[error("untrusted asset URL")]
    UntrustedAssetUrl,
    #[error("manifest {manifest} doesn't match release {tag}")]
    VersionMismatch { tag: String, manifest: String },
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CheckError {
    #[error(transparent)]
    Release(#[from] ReleaseError),
    #[error(transparent)]
    Update(#[from] UpdateError),
}

/// The fields of a GitHub release this checker reads.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Release {
    pub tag_name: String,
    pub draft: bool,
    pub prerelease: bool,
    pub assets: Vec<Asset>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Asset {
    pub name: String,
    pub browser_download_url: Url,
}

/// The version of a Linux release tag (`linux-v1.2.0` → 1.2.0); None for any other tag.
pub fn tag_version(tag: &str) -> Option<SemanticVersion> {
    let rest = tag.strip_prefix(TAG_PREFIX)?;
    if !rest.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    SemanticVersion::parse(rest).ok()
}

/// The highest eligible Linux release newer than the running version (None: up to date). Drafts are always ignored;
/// stable builds see only stable releases, prerelease builds (or the opt-in) also GitHub pre-releases. All pages are
/// read because the API sorts by creation date, not version.
pub fn newest_eligible_release(
    fetch: &mut dyn FnMut(&Url) -> Result<Vec<u8>, ReleaseError>,
    current_version: &str,
    include_prereleases: bool,
) -> Result<Option<(Release, SemanticVersion)>, CheckError> {
    let running = SemanticVersion::parse(current_version)?;
    let mut best: Option<(Release, SemanticVersion)> = None;
    // shortcut: reads at most MAX_PAGES × PER_PAGE (150) releases, raise MAX_PAGES if the project ever has more.
    for page in 1..=MAX_PAGES {
        let url = Url::parse(&format!("{RELEASES_API}?per_page={PER_PAGE}&page={page}"))
            .expect("constant URL");
        let data = fetch(&url)?;
        if data.len() > MAX_MANIFEST_BYTES {
            return Err(ReleaseError::MalformedReleaseList.into());
        }
        let list: Vec<Release> =
            serde_json::from_slice(&data).map_err(|_| ReleaseError::MalformedReleaseList)?;
        let count = list.len();
        for r in list.into_iter().filter(|r| !r.draft) {
            // Other tags are skipped; a stable build also skips a SemVer-prerelease tag not flagged as one.
            let Some(v) = tag_version(&r.tag_name) else {
                continue;
            };
            if !(include_prereleases || (!r.prerelease && !v.is_prerelease())) {
                continue;
            }
            if v > running && best.as_ref().is_none_or(|b| v > b.1) {
                best = Some((r, v));
            }
        }
        if count < PER_PAGE {
            break;
        }
    }
    Ok(best)
}

/// The URL of the release asset `name`, which must be https on an allowed host, without port or user info.
pub fn asset_url(release: &Release, name: &str) -> Result<Url, ReleaseError> {
    let url = release
        .assets
        .iter()
        .find(|a| a.name == name)
        .map(|a| a.browser_download_url.clone())
        .ok_or_else(|| ReleaseError::Incomplete(release.tag_name.clone()))?;
    let host_ok = url
        .host_str()
        .is_some_and(|h| ASSET_HOSTS.contains(&h.to_ascii_lowercase().as_str()));
    if url.scheme() != "https"
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || !host_ok
    {
        return Err(ReleaseError::UntrustedAssetUrl);
    }
    Ok(url)
}

/// Fetches the release's manifest and signature (capped), verifies them, and checks that the signed version equals
/// the tag's: a validly signed older manifest attached to a newer tag must not pass.
pub fn fetch_verified_manifest(
    verifier: &UpdateVerifier,
    release: &Release,
    tag_version: &SemanticVersion,
    fetch: &mut dyn FnMut(&Url) -> Result<Vec<u8>, ReleaseError>,
) -> Result<UpdateManifest, CheckError> {
    // No fallback to an older release when the newest eligible one has no usable manifest: silently offering
    // the older one would hide the newest (possibly security) release, which is what the floor guards against.
    let manifest_url = asset_url(release, MANIFEST_ASSET)?;
    let signature_url = asset_url(release, SIGNATURE_ASSET)?;
    let data = fetch(&manifest_url)?;
    let signature = fetch(&signature_url)?;
    if data.len() > MAX_MANIFEST_BYTES || signature.len() > MAX_SIGNATURE_BYTES {
        return Err(UpdateError::MalformedManifest("too large".into()).into());
    }
    let m = verifier.verify_manifest(&data, &String::from_utf8_lossy(&signature))?;
    if SemanticVersion::parse(&m.version)? != *tag_version {
        return Err(ReleaseError::VersionMismatch {
            tag: tag_version.to_string(),
            manifest: m.version,
        }
        .into());
    }
    Ok(m)
}

/// A verified manifest of the newest eligible release and what the policy made of it.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub manifest: UpdateManifest,
    pub decision: Decision,
    /// The floor entry to persist (None = keep the stored one).
    pub record: Option<(Channel, UpdateRecord)>,
}

/// One whole check: discovery, verified manifest, version-equals-tag, then `UpdatePolicy`. None = no newer release.
/// The caller persists `record` whatever the decision, as the Mac's UpdateChecker does.
pub fn check(
    verifier: &UpdateVerifier,
    current_version: &str,
    include_prereleases: bool,
    last_accepted: &BTreeMap<Channel, UpdateRecord>,
    now: DateTime<Utc>,
    fetch: &mut dyn FnMut(&Url) -> Result<Vec<u8>, ReleaseError>,
) -> Result<Option<Found>, CheckError> {
    let Some((release, tag)) =
        newest_eligible_release(fetch, current_version, include_prereleases)?
    else {
        return Ok(None);
    };
    let manifest = fetch_verified_manifest(verifier, &release, &tag, fetch)?;
    let policy = UpdatePolicy {
        current_version: current_version.to_string(),
        include_prereleases,
        last_accepted: last_accepted.clone(),
        now,
    };
    let (decision, record) = policy.evaluate(&manifest)?;
    let channel = UpdatePolicy::channel(&manifest)?;
    Ok(Some(Found {
        manifest,
        decision,
        record: record.map(|r| (channel, r)),
    }))
}

/// The user-facing message for a failed check or download (port of `UpdateChecker.describe`).
pub fn describe(error: &CheckError) -> String {
    match error {
        CheckError::Release(e) => match e {
            ReleaseError::Http(403 | 429) => {
                "GitHub's limit for update checks was reached (about 60 per hour). Try again later.".into()
            }
            ReleaseError::Http(status) => {
                format!("GitHub answered with HTTP status {status}. Try again later.")
            }
            ReleaseError::Transport(message) => format!("GitHub couldn't be reached ({message})."),
            ReleaseError::MalformedReleaseList => {
                "GitHub's release list couldn't be read. Nothing was downloaded.".into()
            }
            ReleaseError::Incomplete(_) => "The update information for the newest release is incomplete (manifest or signature missing). Nothing was downloaded.".into(),
            ReleaseError::UntrustedAssetUrl => {
                "The update information points outside GitHub. Nothing was downloaded.".into()
            }
            ReleaseError::VersionMismatch { tag, manifest } => format!(
                "The signed update information ({manifest}) doesn't match release {tag}. Nothing was downloaded."
            ),
        },
        CheckError::Update(e) => match e {
            UpdateError::BadSignature | UpdateError::InvalidSignatureEncoding => {
                "The update information isn't signed by Keyloom's key. Nothing was downloaded.".into()
            }
            UpdateError::HashMismatch { .. } | UpdateError::SizeMismatch { .. } | UpdateError::TooLarge { .. } => {
                "The download doesn't match the signed checksum and was deleted.".into()
            }
            UpdateError::InsecureUrl => {
                "The update points to an insecure address. Nothing was downloaded.".into()
            }
            UpdateError::Expired(_) => "The update information has expired (possibly an old copy replayed). Nothing was downloaded.".into(),
            UpdateError::StaleManifest => "The update information is older than what this computer has already seen (possibly an old copy replayed). Nothing was downloaded.".into(),
            UpdateError::Cancelled => "The download was cancelled.".into(),
            UpdateError::Io(_, message) => message.clone(),
            e => format!("The update information is invalid ({e})."),
        },
    }
}
