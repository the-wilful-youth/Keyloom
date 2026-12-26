#![allow(dead_code)]

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use chrono::{DateTime, Utc};
use ed25519_dalek::{Signer, SigningKey};
use keyloom_update::UpdateManifest;
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicU8, Ordering};

static NEXT: AtomicU8 = AtomicU8::new(1);

/// A fresh deterministic key per call (tests never need a CSPRNG).
pub fn new_key() -> SigningKey {
    SigningKey::from_bytes(&[NEXT.fetch_add(1, Ordering::Relaxed); 32])
}

pub fn sign(data: &[u8], key: &SigningKey) -> String {
    B64.encode(key.sign(data).to_bytes())
}

pub fn sha_hex(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub fn date(secs: i64) -> DateTime<Utc> {
    DateTime::from_timestamp(secs, 0).unwrap()
}

pub fn manifest(
    version: &str,
    url: &str,
    sha256: String,
    size: i64,
    published: i64,
) -> UpdateManifest {
    UpdateManifest {
        version: version.into(),
        build: 1,
        minimum_system_version: "14.0".into(),
        url: url.parse().unwrap(),
        sha256,
        size,
        release_notes: String::new(),
        published_at: date(published),
        expires_at: None,
        artifacts: Vec::new(),
    }
}
