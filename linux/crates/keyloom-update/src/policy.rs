use crate::{SemanticVersion, UpdateError, UpdateManifest};
use chrono::{DateTime, Utc};
use keyloom_core::model::iso8601;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The newest manifest accepted so far on one channel; persisted by the app between checks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateRecord {
    pub version: String,
    #[serde(with = "iso8601")]
    pub published_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    Stable,
    Prerelease,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// Newer than the running app, on an allowed channel.
    Offer,
    /// Valid, nothing to offer.
    NotNewer,
    IgnoredPrerelease,
}

/// Pure replay/freeze/downgrade/channel rules, applied to a manifest whose signature already verified.
#[derive(Debug, Clone)]
pub struct UpdatePolicy {
    pub current_version: String,
    pub include_prereleases: bool,
    /// Newest accepted manifest per channel. Channels are tracked apart so a beta published after a stable release
    /// doesn't make that stable manifest look stale once the user leaves the beta channel.
    pub last_accepted: BTreeMap<Channel, UpdateRecord>,
    pub now: DateTime<Utc>,
}

impl UpdatePolicy {
    pub fn new(current_version: impl Into<String>) -> Self {
        UpdatePolicy {
            current_version: current_version.into(),
            include_prereleases: false,
            last_accepted: BTreeMap::new(),
            now: Utc::now(),
        }
    }

    pub fn channel(m: &UpdateManifest) -> Result<Channel, UpdateError> {
        Ok(if SemanticVersion::parse(&m.version)?.is_prerelease() {
            Channel::Prerelease
        } else {
            Channel::Stable
        })
    }

    /// Fails with `Expired` / `StaleManifest` for manifests that must not be trusted (the caller shows an error and
    /// must not record them). Otherwise returns the decision and the record to persist (None = keep the stored one).
    pub fn evaluate(
        &self,
        m: &UpdateManifest,
    ) -> Result<(Decision, Option<UpdateRecord>), UpdateError> {
        if let Some(expiry) = m.expires_at.filter(|e| *e <= self.now) {
            return Err(UpdateError::Expired(expiry));
        }
        let channel = Self::channel(m)?;
        if channel == Channel::Prerelease && !self.include_prereleases {
            return Ok((Decision::IgnoredPrerelease, None));
        }
        let last = self.last_accepted.get(&channel);
        if last.is_some_and(|l| m.published_at < l.published_at) {
            return Err(UpdateError::StaleManifest);
        }
        let record = match last {
            Some(l) if m.published_at <= l.published_at => None,
            _ => Some(UpdateRecord {
                version: m.version.clone(),
                published_at: m.published_at,
            }),
        };
        let newer =
            SemanticVersion::parse(&m.version)? > SemanticVersion::parse(&self.current_version)?;
        Ok((
            if newer {
                Decision::Offer
            } else {
                Decision::NotNewer
            },
            record,
        ))
    }
}
