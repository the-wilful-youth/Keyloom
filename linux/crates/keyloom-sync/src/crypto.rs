//! Keys, recovery codes and the authenticated envelope used for bundles and manifests (port of `SyncCrypto.swift`).
//! Format: docs/sync-format.md at the repository root.

use std::fmt;
use std::io::Read;

use aes_gcm::aead::{Aead, Payload};
use aes_gcm::{Aes256Gcm, KeyInit, Nonce};
use chrono::{DateTime, Utc};
use hkdf::Hkdf;
use rand::RngCore;
use rand::rngs::OsRng;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use unicode_segmentation::UnicodeSegmentation;

use crate::error::{SyncError, SyncLimits, is_valid_sync_device_id};
use crate::password::SyncPasswordKey;
use keyloom_storage::SyncRecord;

// MARK: - Keyring

/// One key epoch: an id and its 32-byte secret. `Debug` never prints the secret.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Epoch {
    pub id: u32,
    #[serde(with = "crate::serde_util::base64_bytes")]
    pub(crate) secret: Vec<u8>,
}

impl fmt::Debug for Epoch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Epoch({})", self.id)
    }
}

/// Random 256-bit secrets, one per key epoch. The newest (`current_key_id`) encrypts; older ones only decrypt.
/// Stored as JSON (`currentKeyID`, `epochs`, `password`) in the key store; never logged (`Debug` hides secrets).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncKeyring {
    #[serde(rename = "currentKeyID")]
    current_key_id: u32,
    epochs: Vec<Epoch>,
    /// Opens the key file (SyncPassword). None for a group set up before sync passwords.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) password: Option<SyncPasswordKey>,
}

impl fmt::Debug for SyncKeyring {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.description())
    }
}

impl fmt::Display for SyncKeyring {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.description())
    }
}

impl SyncKeyring {
    fn new(current_key_id: u32, epochs: Vec<Epoch>, password: Option<SyncPasswordKey>) -> Self {
        SyncKeyring {
            current_key_id,
            epochs,
            password,
        }
    }

    pub fn current_key_id(&self) -> u32 {
        self.current_key_id
    }

    pub fn has_password(&self) -> bool {
        self.password.is_some()
    }

    pub fn password_key(&self) -> Option<&SyncPasswordKey> {
        self.password.as_ref()
    }

    pub fn key_ids(&self) -> Vec<u32> {
        let mut ids: Vec<u32> = self.epochs.iter().map(|e| e.id).collect();
        ids.sort_unstable();
        ids
    }

    /// Never prints secrets.
    pub fn description(&self) -> String {
        format!(
            "SyncKeyring(current: {}, epochs: {:?})",
            self.current_key_id,
            self.key_ids()
        )
    }

    /// Tells two keyrings apart without keeping their secrets around: SHA-256 over every epoch's id (big-endian) and
    /// secret, in id order. Treat it as sensitive anyway: compare it in memory, never log or store it.
    pub fn comparison_digest(&self) -> [u8; 32] {
        let mut sorted: Vec<&Epoch> = self.epochs.iter().collect();
        sorted.sort_by_key(|e| e.id);
        let mut hash = Sha256::new();
        for e in sorted {
            hash.update(e.id.to_be_bytes());
            hash.update(&e.secret);
        }
        hash.finalize().into()
    }

    /// A new sync group with a fresh random secret (epoch 1).
    pub fn generate() -> Self {
        Self::new(
            1,
            vec![Epoch {
                id: 1,
                secret: random_bytes(32),
            }],
            None,
        )
    }

    /// Pairing: replaces whatever this device had with the group's current key.
    pub fn from_recovery_code(code: &str) -> Result<Self, RecoveryCodeError> {
        let (id, secret) = SyncRecoveryCode::decode(code)?;
        Ok(Self::new(id, vec![Epoch { id, secret }], None))
    }

    /// The current epoch as text: sealed in the key file, never shown (older epochs travel in encrypted manifests).
    pub fn recovery_code(&self) -> String {
        let secret = self
            .secret(self.current_key_id)
            .expect("the current epoch is always present");
        SyncRecoveryCode::encode(self.current_key_id, secret)
    }

    /// New random epoch; older ones stay for reading existing bundles.
    pub fn rotated(&self) -> Self {
        let id = self.epochs.iter().map(|e| e.id).max().unwrap_or(0) + 1;
        let mut epochs = self.epochs.clone();
        epochs.push(Epoch {
            id,
            secret: random_bytes(32),
        });
        Self::new(id, epochs, self.password.clone())
    }

    /// After another device rotated: adds the code's epoch, keeping older ones read-only. Never downgrades.
    pub fn adopting(&self, recovery_code: &str) -> Result<Self, SyncError> {
        let (id, secret) = SyncRecoveryCode::decode(recovery_code)?;
        if let Some(existing) = self.secret(id) {
            if existing != secret.as_slice() {
                return Err(SyncError::KeyIdCollision(id));
            }
            return Ok(self.clone());
        }
        let mut epochs = self.epochs.clone();
        epochs.push(Epoch { id, secret });
        Ok(Self::new(
            id.max(self.current_key_id),
            epochs,
            self.password.clone(),
        ))
    }

    /// Every epoch but the current one, by id.
    pub fn retired_epochs(&self) -> Vec<Epoch> {
        let mut out: Vec<Epoch> = self
            .epochs
            .iter()
            .filter(|e| e.id != self.current_key_id)
            .cloned()
            .collect();
        out.sort_by_key(|e| e.id);
        out
    }

    /// Learns older epochs from a manifest sealed with the *current* key. Only ids below the current one, never replaced.
    pub fn merge_retired(&mut self, others: &[Epoch]) -> bool {
        let mut changed = false;
        for e in others {
            if e.id < self.current_key_id && self.secret(e.id).is_none() && e.secret.len() == 32 {
                self.epochs.push(e.clone());
                changed = true;
            }
        }
        changed
    }

    pub(crate) fn secret(&self, id: u32) -> Option<&[u8]> {
        self.epochs
            .iter()
            .find(|e| e.id == id)
            .map(|e| e.secret.as_slice())
    }

    pub(crate) fn key(&self, id: u32, purpose: EnvelopeKind) -> Option<[u8; 32]> {
        self.secret(id).map(|s| Self::derive(s, id, purpose))
    }

    /// HKDF-SHA256, salt `keyloom-sync`, info `keyloom.sync.v1.<bundle|manifest>.epoch<id>`.
    pub(crate) fn derive(secret: &[u8], key_id: u32, purpose: EnvelopeKind) -> [u8; 32] {
        let label = match purpose {
            EnvelopeKind::Bundle => "bundle",
            EnvelopeKind::Manifest => "manifest",
        };
        let info = format!("keyloom.sync.v1.{label}.epoch{key_id}");
        let mut out = [0u8; 32];
        Hkdf::<Sha256>::new(Some(b"keyloom-sync"), secret)
            .expand(info.as_bytes(), &mut out)
            .expect("32 bytes is a valid HKDF-SHA256 length");
        out
    }
}

pub(crate) fn random_bytes(n: usize) -> Vec<u8> {
    let mut v = vec![0u8; n];
    OsRng.fill_bytes(&mut v);
    v
}

// MARK: - Recovery code

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecoveryCodeError {
    /// The offending character (an extended grapheme cluster, as Swift's `Character`).
    InvalidCharacter(String),
    WrongLength(usize),
    ChecksumMismatch,
    UnsupportedVersion(u8),
}

impl fmt::Display for RecoveryCodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self, f)
    }
}

impl std::error::Error for RecoveryCodeError {}

/// 40 bytes = version (1) + key id (4, big-endian) + secret (32) + first 3 bytes of SHA-256 over the rest,
/// written as 64 Crockford base32 characters in 16 groups of 4.
pub struct SyncRecoveryCode;

impl SyncRecoveryCode {
    const ALPHABET: &'static [u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

    pub fn encode(key_id: u32, secret: &[u8]) -> String {
        let mut bytes = vec![1u8];
        bytes.extend_from_slice(&key_id.to_be_bytes());
        bytes.extend_from_slice(secret);
        let digest = Sha256::digest(&bytes);
        bytes.extend_from_slice(&digest[..3]);
        let mut chars = Vec::new();
        let (mut buffer, mut bits) = (0u32, 0u32);
        for b in bytes {
            buffer = (buffer << 8) | u32::from(b);
            bits += 8;
            while bits >= 5 {
                bits -= 5;
                chars.push(Self::ALPHABET[((buffer >> bits) & 31) as usize]);
            }
            buffer &= (1 << bits) - 1;
        }
        chars
            .chunks(4)
            .map(|c| String::from_utf8_lossy(c).into_owned())
            .collect::<Vec<_>>()
            .join("-")
    }

    pub fn decode(code: &str) -> Result<(u32, Vec<u8>), RecoveryCodeError> {
        let mut values = Vec::new();
        for ch in code.to_uppercase().graphemes(true) {
            if ch == "-" || ch.chars().all(char::is_whitespace) {
                continue;
            }
            let mapped = match ch {
                "O" => "0",
                "I" | "L" => "1",
                other => other,
            };
            let v = (mapped.len() == 1)
                .then(|| {
                    Self::ALPHABET
                        .iter()
                        .position(|&a| a == mapped.as_bytes()[0])
                })
                .flatten()
                .ok_or_else(|| RecoveryCodeError::InvalidCharacter(ch.to_string()))?;
            values.push(v as u32);
        }
        if values.len() != 64 {
            return Err(RecoveryCodeError::WrongLength(values.len()));
        }
        let mut bytes = Vec::with_capacity(40);
        let (mut buffer, mut bits) = (0u32, 0u32);
        for v in values {
            buffer = (buffer << 5) | v;
            bits += 5;
            if bits >= 8 {
                bits -= 8;
                bytes.push(((buffer >> bits) & 0xFF) as u8);
            }
            buffer &= (1 << bits) - 1;
        }
        if Sha256::digest(&bytes[..37])[..3] != bytes[37..] {
            return Err(RecoveryCodeError::ChecksumMismatch);
        }
        if bytes[0] != 1 {
            return Err(RecoveryCodeError::UnsupportedVersion(bytes[0]));
        }
        let id = u32::from_be_bytes([bytes[1], bytes[2], bytes[3], bytes[4]]);
        Ok((id, bytes[5..37].to_vec()))
    }
}

// MARK: - Envelope

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EnvelopeKind {
    Bundle = 1,
    Manifest = 2,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncEnvelopeHeader {
    pub kind: EnvelopeKind,
    pub key_id: u32,
    pub device_id: String,
    pub sequence: i64,
    /// Bundles: the sequence of the previous bundle from this device (the bundle covers journal entries (previous, sequence]).
    pub previous: i64,
    /// Informational only: ordering never depends on clocks.
    pub created_at: DateTime<Utc>,
}

/// magic "KLSB" | version u8 (1) | kind u8 | flags u8 (bit0 = LZFSE) | deviceID length u8 | keyID u32 | sequence u64 |
/// previous u64 | createdAt ms i64 | deviceID UTF-8 | AES-GCM nonce (12) | ciphertext | tag (16). Integers big-endian.
/// Everything before the nonce is the additional authenticated data.
pub struct SyncEnvelope;

impl SyncEnvelope {
    pub const MAGIC: &'static [u8; 4] = b"KLSB";
    pub const VERSION: u8 = 1;
    pub const FIXED_HEADER: usize = 36;

    pub(crate) fn seal(
        plaintext: &[u8],
        header: &SyncEnvelopeHeader,
        keyring: &SyncKeyring,
        limits: &SyncLimits,
    ) -> Result<Vec<u8>, SyncError> {
        if plaintext.len() > limits.max_plaintext_bytes {
            return Err(SyncError::Oversize);
        }
        if !is_valid_sync_device_id(&header.device_id) {
            return Err(SyncError::InvalidDeviceId(header.device_id.clone()));
        }
        let key = keyring
            .key(header.key_id, header.kind)
            .ok_or(SyncError::UnknownKey(header.key_id))?;
        let compressed = compress(plaintext);
        let mut out = Self::MAGIC.to_vec();
        out.extend_from_slice(&[
            Self::VERSION,
            header.kind as u8,
            u8::from(compressed.is_some()),
            header.device_id.len() as u8,
        ]);
        out.extend_from_slice(&header.key_id.to_be_bytes());
        out.extend_from_slice(&header.sequence.to_be_bytes());
        out.extend_from_slice(&header.previous.to_be_bytes());
        out.extend_from_slice(&millis_rounded(&header.created_at).to_be_bytes());
        out.extend_from_slice(header.device_id.as_bytes());
        let sealed = aes_seal(&key, compressed.as_deref().unwrap_or(plaintext), &out);
        out.extend_from_slice(&sealed);
        if out.len() > limits.max_envelope_bytes {
            return Err(SyncError::Oversize);
        }
        Ok(out)
    }

    pub(crate) fn open(
        data: &[u8],
        kind: EnvelopeKind,
        keyring: &SyncKeyring,
        limits: &SyncLimits,
    ) -> Result<(SyncEnvelopeHeader, Vec<u8>), SyncError> {
        if data.len() > limits.max_envelope_bytes {
            return Err(SyncError::Oversize);
        }
        if data.len() < 4 || &data[..4] != Self::MAGIC {
            return Err(SyncError::BadMagic);
        }
        if data.len() < 5 || data[4] != Self::VERSION {
            return Err(SyncError::UnsupportedVersion(
                data.get(4).copied().unwrap_or(0),
            ));
        }
        if data.len() < Self::FIXED_HEADER {
            return Err(SyncError::Malformed("truncated header".into()));
        }
        if data[5] != kind as u8 {
            return Err(SyncError::WrongKind);
        }
        let (flags, id_length) = (data[6], data[7] as usize);
        if flags & !1 != 0 {
            return Err(SyncError::Malformed("unknown flags".into()));
        }
        let header_end = Self::FIXED_HEADER + id_length;
        if data.len() < header_end + 12 + 16 {
            return Err(SyncError::Malformed("truncated".into()));
        }
        let device_id = std::str::from_utf8(&data[Self::FIXED_HEADER..header_end])
            .ok()
            .filter(|id| is_valid_sync_device_id(id))
            .ok_or_else(|| SyncError::Malformed("device id".into()))?;
        let be8 = |o: usize| i64::from_be_bytes(data[o..o + 8].try_into().expect("8 bytes"));
        let header = SyncEnvelopeHeader {
            kind,
            key_id: u32::from_be_bytes(data[8..12].try_into().expect("4 bytes")),
            device_id: device_id.to_string(),
            sequence: be8(12),
            previous: be8(20),
            created_at: DateTime::from_timestamp_millis(be8(28)).unwrap_or_default(),
        };
        let key = keyring
            .key(header.key_id, kind)
            .ok_or(SyncError::UnknownKey(header.key_id))?;
        let body = aes_open(&key, &data[header_end..], &data[..header_end])
            .ok_or(SyncError::AuthenticationFailed)?;
        if flags & 1 == 1 {
            Ok((header, decompress(&body, limits.max_plaintext_bytes)?))
        } else {
            Ok((header, body))
        }
    }
}

/// Swift's `(timeIntervalSince1970 * 1000).rounded()`.
fn millis_rounded(d: &DateTime<Utc>) -> i64 {
    d.timestamp() * 1000 + (i64::from(d.timestamp_subsec_nanos()) + 500_000) / 1_000_000
}

/// nonce (12, random) ‖ ciphertext ‖ tag (16), as CryptoKit's `SealedBox.combined`.
pub(crate) fn aes_seal(key: &[u8; 32], plaintext: &[u8], aad: &[u8]) -> Vec<u8> {
    let nonce = random_bytes(12);
    let cipher = Aes256Gcm::new(key.into());
    let ct = cipher
        .encrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .expect("AES-GCM sealing cannot fail for in-memory buffers");
    let mut out = nonce;
    out.extend_from_slice(&ct);
    out
}

/// None when the combined box is too short or doesn't authenticate.
pub(crate) fn aes_open(key: &[u8; 32], combined: &[u8], aad: &[u8]) -> Option<Vec<u8>> {
    if combined.len() < 28 {
        return None;
    }
    let (nonce, ct) = combined.split_at(12);
    Aes256Gcm::new(key.into())
        .decrypt(Nonce::from_slice(nonce), Payload { msg: ct, aad })
        .ok()
}

/// None when compression doesn't help (output larger than the input, as Apple's buffer API reports).
pub(crate) fn compress(input: &[u8]) -> Option<Vec<u8>> {
    if input.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(input.len());
    lzfse_rust::encode_bytes(input, &mut out).ok()?;
    (out.len() <= input.len()).then_some(out)
}

/// Bounded: output that would exceed `limit` is rejected (no decompression bombs).
pub(crate) fn decompress(input: &[u8], limit: usize) -> Result<Vec<u8>, SyncError> {
    if input.is_empty() {
        return Err(SyncError::Malformed("empty compressed payload".into()));
    }
    let mut decoder = lzfse_rust::LzfseRingDecoder::default();
    let mut out = Vec::new();
    decoder
        .reader_bytes(input)
        .take(limit as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|_| SyncError::Malformed("compressed payload".into()))?;
    if out.is_empty() {
        return Err(SyncError::Malformed("compressed payload".into()));
    }
    if out.len() > limit {
        return Err(SyncError::Oversize);
    }
    Ok(out)
}

// MARK: - Bundle and manifest payloads

pub struct SyncBundle;

impl SyncBundle {
    pub fn encode(
        records: &[SyncRecord],
        device_id: &str,
        sequence: i64,
        previous: i64,
        created_at: DateTime<Utc>,
        keyring: &SyncKeyring,
        limits: &SyncLimits,
    ) -> Result<Vec<u8>, SyncError> {
        if records.len() > limits.max_records_per_bundle {
            return Err(SyncError::Oversize);
        }
        let header = SyncEnvelopeHeader {
            kind: EnvelopeKind::Bundle,
            key_id: keyring.current_key_id(),
            device_id: device_id.to_string(),
            sequence,
            previous,
            created_at,
        };
        let json = serde_json::to_vec(records).map_err(|e| SyncError::Malformed(e.to_string()))?;
        SyncEnvelope::seal(&json, &header, keyring, limits)
    }

    pub fn decode(
        data: &[u8],
        keyring: &SyncKeyring,
        limits: &SyncLimits,
    ) -> Result<(SyncEnvelopeHeader, Vec<SyncRecord>), SyncError> {
        let (header, body) = SyncEnvelope::open(data, EnvelopeKind::Bundle, keyring, limits)?;
        if header.previous < 0 || header.sequence <= header.previous {
            return Err(SyncError::Malformed("sequence range".into()));
        }
        let records: Vec<SyncRecord> =
            serde_json::from_slice(&body).map_err(|_| SyncError::Malformed("records".into()))?;
        if records.len() > limits.max_records_per_bundle {
            return Err(SyncError::Oversize);
        }
        Ok((header, records))
    }
}

/// Per-device metadata, sealed like a bundle. `retired_keys` lets a device paired after a rotation read older bundles;
/// it is only trusted when sealed with the current key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncManifest {
    #[serde(rename = "deviceID")]
    pub device_id: String,
    pub name: String,
    #[serde(rename = "latestSequence")]
    pub latest_sequence: i64,
    #[serde(rename = "retiredKeys")]
    pub retired_keys: Vec<Epoch>,
}

impl SyncManifest {
    pub fn seal(
        &self,
        keyring: &SyncKeyring,
        created_at: DateTime<Utc>,
        limits: &SyncLimits,
    ) -> Result<Vec<u8>, SyncError> {
        let header = SyncEnvelopeHeader {
            kind: EnvelopeKind::Manifest,
            key_id: keyring.current_key_id(),
            device_id: self.device_id.clone(),
            sequence: self.latest_sequence,
            previous: 0,
            created_at,
        };
        let json = serde_json::to_vec(self).map_err(|e| SyncError::Malformed(e.to_string()))?;
        SyncEnvelope::seal(&json, &header, keyring, limits)
    }

    /// Returns the key id it was sealed with and the manifest.
    pub fn open(
        data: &[u8],
        device_id: &str,
        keyring: &SyncKeyring,
        limits: &SyncLimits,
    ) -> Result<(u32, SyncManifest), SyncError> {
        let (header, body) = SyncEnvelope::open(data, EnvelopeKind::Manifest, keyring, limits)?;
        let m: SyncManifest =
            serde_json::from_slice(&body).map_err(|_| SyncError::Malformed("manifest".into()))?;
        if header.device_id != device_id {
            return Err(SyncError::DeviceMismatch {
                expected: device_id.to_string(),
                found: header.device_id,
            });
        }
        if m.device_id != device_id || m.latest_sequence != header.sequence || m.latest_sequence < 0
        {
            return Err(SyncError::Malformed("manifest fields".into()));
        }
        Ok((header.key_id, m))
    }
}
