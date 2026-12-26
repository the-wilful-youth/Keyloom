use crate::{Arch, PackageFormat, SemanticVersion, UpdateError};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use chrono::{DateTime, Utc};
use ed25519_dalek::{Signature, VerifyingKey};
use keyloom_core::model::iso8601;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use url::Url;

/// The signed release manifest (`manifest.json`), the macOS fields plus the Linux `artifacts` list (README.md).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateManifest {
    /// Semantic version, e.g. "1.2.0".
    pub version: String,
    pub build: i64,
    /// macOS: minimum macOS version. Linux manifests carry it for format compatibility; the Linux checker ignores it.
    pub minimum_system_version: String,
    /// Default artifact download (https). On Linux: the x86_64 tarball, also listed in `artifacts`.
    pub url: Url,
    /// Lowercase hex SHA-256 of the `url` artifact.
    pub sha256: String,
    /// Byte count of the `url` artifact.
    pub size: i64,
    pub release_notes: String,
    #[serde(with = "iso8601")]
    pub published_at: DateTime<Utc>,
    /// Optional: after this instant the manifest is refused (limits how long a stale manifest can be replayed).
    #[serde(
        default,
        with = "iso8601::option",
        skip_serializing_if = "Option::is_none"
    )]
    pub expires_at: Option<DateTime<Utc>>,
    /// Linux: one entry per package format and architecture. Absent in macOS manifests (ignored there).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub artifacts: Vec<Artifact>,
}

/// One downloadable package of a Linux release.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Artifact {
    pub format: PackageFormat,
    pub arch: Arch,
    pub url: Url,
    pub sha256: String,
    pub size: i64,
}

/// Something whose bytes a signed manifest pins: the manifest's default artifact or one of its `artifacts`.
pub trait Pinned {
    fn sha256(&self) -> &str;
    fn size(&self) -> i64;
}

impl Pinned for UpdateManifest {
    fn sha256(&self) -> &str {
        &self.sha256
    }
    fn size(&self) -> i64 {
        self.size
    }
}

impl Pinned for Artifact {
    fn sha256(&self) -> &str {
        &self.sha256
    }
    fn size(&self) -> i64 {
        self.size
    }
}

impl UpdateManifest {
    /// Pretty-printed with sorted keys, as the Swift encoder writes it (tests and tooling; the signature always covers
    /// the bytes as published, never a re-encoding).
    pub fn encode(&self) -> Vec<u8> {
        let value = serde_json::to_value(self).expect("manifest serializes");
        serde_json::to_vec_pretty(&value).expect("value serializes")
    }

    /// The artifact for an architecture and package format (unknown formats/architectures are never chosen).
    pub fn artifact(&self, arch: Arch, format: PackageFormat) -> Option<&Artifact> {
        if matches!(arch, Arch::Unknown) || matches!(format, PackageFormat::Unknown) {
            return None;
        }
        self.artifacts
            .iter()
            .find(|a| a.arch == arch && a.format == format)
    }

    /// The artifact for the running system: its architecture and the package format of the installed package manager
    /// (`PackageFormat::detect`). None when the release has no build for it.
    pub fn artifact_for_this_system(&self) -> Option<&Artifact> {
        self.artifact(
            Arch::current(),
            PackageFormat::detect(crate::command_exists),
        )
    }
}

fn pin_is_valid(sha256: &str, size: i64) -> bool {
    size > 0 && sha256.len() == 64 && sha256.bytes().all(|b| b.is_ascii_hexdigit())
}

#[derive(Debug, Clone)]
pub struct UpdateVerifier {
    pub public_key: VerifyingKey,
}

impl UpdateVerifier {
    pub fn new(public_key: VerifyingKey) -> Self {
        UpdateVerifier { public_key }
    }

    /// Accepts the contents of update-public-key.txt: base64 raw 32-byte key; `#` lines are comments.
    /// Fails with `NoPublicKey` for the placeholder so the app falls back to "open releases page".
    pub fn from_public_key_file(text: &str) -> Result<Self, UpdateError> {
        let line = text
            .lines()
            .map(|l| l.trim_matches([' ', '\t', '\r']))
            .find(|l| !l.is_empty() && !l.starts_with('#'));
        let line = match line {
            Some(l) if l != "PLACEHOLDER" => l,
            _ => return Err(UpdateError::NoPublicKey),
        };
        let raw: [u8; 32] = B64
            .decode(line)
            .ok()
            .and_then(|r| r.try_into().ok())
            .ok_or(UpdateError::InvalidPublicKey)?;
        let key = VerifyingKey::from_bytes(&raw).map_err(|_| UpdateError::InvalidPublicKey)?;
        Ok(Self::new(key))
    }

    /// The key compiled into this build (`BUNDLED_PUBLIC_KEY_FILE`).
    pub fn bundled() -> Result<Self, UpdateError> {
        Self::from_public_key_file(crate::BUNDLED_PUBLIC_KEY_FILE)
    }

    /// Verifies the detached signature (base64 of the raw 64-byte Ed25519 signature) over the exact manifest bytes,
    /// then decodes. Nothing in the manifest is trusted before the signature check passes.
    pub fn verify_manifest(
        &self,
        data: &[u8],
        signature: &str,
    ) -> Result<UpdateManifest, UpdateError> {
        let sig: [u8; 64] = B64
            .decode(signature.trim())
            .ok()
            .and_then(|s| s.try_into().ok())
            .ok_or(UpdateError::InvalidSignatureEncoding)?;
        self.public_key
            .verify_strict(data, &Signature::from_bytes(&sig))
            .map_err(|_| UpdateError::BadSignature)?;
        let m: UpdateManifest = serde_json::from_slice(data)
            .map_err(|e| UpdateError::MalformedManifest(e.to_string()))?;
        if m.url.scheme() != "https" {
            return Err(UpdateError::InsecureUrl);
        }
        if !pin_is_valid(&m.sha256, m.size) {
            return Err(UpdateError::MalformedManifest(
                "size or sha256 invalid".into(),
            ));
        }
        SemanticVersion::parse(&m.version)?;
        let mut seen = HashSet::new();
        for a in &m.artifacts {
            if a.url.scheme() != "https" {
                return Err(UpdateError::InsecureUrl);
            }
            if !pin_is_valid(&a.sha256, a.size) {
                return Err(UpdateError::MalformedManifest(
                    "size or sha256 invalid".into(),
                ));
            }
            let known =
                !matches!(a.format, PackageFormat::Unknown) && !matches!(a.arch, Arch::Unknown);
            if known && !seen.insert((a.format, a.arch)) {
                return Err(UpdateError::MalformedManifest(format!(
                    "two artifacts for {} {}",
                    a.format, a.arch
                )));
            }
        }
        Ok(m)
    }

    /// Checks a downloaded artifact against its signed pin (size first: cheap, and stops oversized downloads).
    /// Size and hash come from one open descriptor, so the bytes hashed are the bytes of the file the caller then
    /// installs (no stat-then-open race on the path).
    pub fn verify_artifact(&self, path: &Path, pin: &impl Pinned) -> Result<(), UpdateError> {
        let mut f = std::fs::File::open(path)?;
        let size = f.seek(SeekFrom::End(0))? as i64;
        if size != pin.size() {
            return Err(UpdateError::SizeMismatch {
                expected: pin.size(),
                actual: size,
            });
        }
        f.seek(SeekFrom::Start(0))?;
        let mut hasher = Sha256::new();
        let mut buf = vec![0u8; 1 << 20];
        let mut read: i64 = 0;
        while read <= size {
            let n = f.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            read += n as i64;
        }
        if read != size {
            // grew or shrank while being read
            return Err(UpdateError::SizeMismatch {
                expected: pin.size(),
                actual: read,
            });
        }
        let actual = hex(&hasher.finalize());
        let expected = pin.sha256().to_ascii_lowercase();
        if actual != expected {
            return Err(UpdateError::HashMismatch { expected, actual });
        }
        Ok(())
    }
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
