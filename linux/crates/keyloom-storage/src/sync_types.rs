//! Contract types shared by keyloom-storage (implements the sync record APIs) and keyloom-sync (engine, transport,
//! crypto): port of `SyncTypes.swift`. The JSON form of `SyncRecord` is the record of docs/sync-format.md:
//! `modifiedAt` in seconds since 2001-01-01 (Apple reference date), `payload` as base64, optional keys omitted.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use uuid::Uuid;

/// Seconds between 1970-01-01 and 2001-01-01 (Foundation's reference date).
pub const APPLE_REFERENCE_OFFSET: i64 = 978_307_200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum SyncRecordKind {
    Snippet,
    Folder,
    Variable,
}

impl SyncRecordKind {
    pub const ALL: [SyncRecordKind; 3] = [
        SyncRecordKind::Snippet,
        SyncRecordKind::Folder,
        SyncRecordKind::Variable,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            SyncRecordKind::Snippet => "snippet",
            SyncRecordKind::Folder => "folder",
            SyncRecordKind::Variable => "variable",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == s)
    }
}

/// One versioned record as it travels between devices (inside an encrypted bundle). `payload` is the record's JSON
/// (a snippet, a folder, or a variable `{name, value}`); None for tombstones.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncRecord {
    pub kind: SyncRecordKind,
    pub id: String,
    pub revision: i64,
    pub modified_at: DateTime<Utc>,
    pub device_id: String,
    pub deleted: bool,
    pub payload: Option<Vec<u8>>,
    /// The revision the author had last synced (agreed with peers) before making this change; None if it never synced
    /// or the sender predates the field.
    pub base_revision: Option<i64>,
    /// Content hash of that base version; may be a comma-separated list after a resolved conflict. None from senders
    /// that predate the field (then the revision alone decides).
    pub base_hash: Option<String>,
}

impl SyncRecord {
    pub fn new(
        kind: SyncRecordKind,
        id: impl Into<String>,
        revision: i64,
        modified_at: DateTime<Utc>,
        device_id: impl Into<String>,
        deleted: bool,
        payload: Option<Vec<u8>>,
    ) -> Self {
        SyncRecord {
            kind,
            id: id.into(),
            revision,
            modified_at,
            device_id: device_id.into(),
            deleted,
            payload,
            base_revision: None,
            base_hash: None,
        }
    }
}

/// `Date` as Swift's default `JSONEncoder` writes it: seconds since 2001 as a number (integral values without `.0`).
pub fn apple_seconds(d: &DateTime<Utc>) -> f64 {
    (d.timestamp() - APPLE_REFERENCE_OFFSET) as f64 + f64::from(d.timestamp_subsec_nanos()) / 1e9
}

/// Inverse of `apple_seconds`, rounded to microseconds (a `Double` holds no more at this magnitude).
pub fn from_apple_seconds(s: f64) -> Option<DateTime<Utc>> {
    if !s.is_finite() {
        return None;
    }
    let micros = ((s + APPLE_REFERENCE_OFFSET as f64) * 1e6).round();
    if micros.abs() > 9.0e18 {
        return None;
    }
    DateTime::from_timestamp_micros(micros as i64)
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Wire {
    kind: SyncRecordKind,
    id: String,
    revision: i64,
    modified_at: serde_json::Number,
    #[serde(rename = "deviceID")]
    device_id: String,
    deleted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    payload: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    base_revision: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    base_hash: Option<String>,
}

impl Serialize for SyncRecord {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let secs = apple_seconds(&self.modified_at);
        let modified_at = if secs.fract() == 0.0 {
            serde_json::Number::from(secs as i64)
        } else {
            serde_json::Number::from_f64(secs).unwrap_or_else(|| serde_json::Number::from(0))
        };
        Wire {
            kind: self.kind,
            id: self.id.clone(),
            revision: self.revision,
            modified_at,
            device_id: self.device_id.clone(),
            deleted: self.deleted,
            payload: self.payload.as_ref().map(|p| B64.encode(p)),
            base_revision: self.base_revision,
            base_hash: self.base_hash.clone(),
        }
        .serialize(s)
    }
}

impl<'de> Deserialize<'de> for SyncRecord {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        let w = Wire::deserialize(d)?;
        let secs = w
            .modified_at
            .as_f64()
            .ok_or_else(|| D::Error::custom("invalid modifiedAt"))?;
        let modified_at =
            from_apple_seconds(secs).ok_or_else(|| D::Error::custom("invalid modifiedAt"))?;
        let payload = w
            .payload
            .map(|p| B64.decode(p.as_bytes()))
            .transpose()
            .map_err(|_| D::Error::custom("invalid base64 payload"))?;
        Ok(SyncRecord {
            kind: w.kind,
            id: w.id,
            revision: w.revision,
            modified_at,
            device_id: w.device_id,
            deleted: w.deleted,
            payload,
            base_revision: w.base_revision,
            base_hash: w.base_hash,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncApplyResult {
    /// The remote version was stored.
    Applied,
    /// Same content already present (idempotent re-delivery).
    Unchanged,
    /// The local copy is newer and the remote one adds nothing.
    OlderIgnored,
    /// Both sides changed since the last sync: local kept, remote preserved as a conflict for the user.
    Conflict(Uuid),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SyncConflictResolution {
    KeepLocal,
    KeepRemote,
    KeepBoth,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncConflict {
    pub id: Uuid,
    pub kind: SyncRecordKind,
    pub record_id: String,
    pub local: Option<SyncRecord>,
    pub remote: SyncRecord,
    pub detected_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncPeer {
    pub device_id: String,
    pub name: String,
    /// Highest bundle sequence applied from this peer (replay protection).
    pub last_sequence: i64,
    pub last_seen: Option<DateTime<Utc>>,
    pub removed: bool,
    /// Newest sync key epoch this peer is known to have adopted (0 = unknown). Never moves backwards.
    pub key_epoch: u32,
}

impl SyncPeer {
    pub fn new(
        device_id: impl Into<String>,
        name: impl Into<String>,
        last_sequence: i64,
        last_seen: Option<DateTime<Utc>>,
        removed: bool,
    ) -> Self {
        SyncPeer {
            device_id: device_id.into(),
            name: name.into(),
            last_sequence,
            last_seen,
            removed,
            key_epoch: 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn record_json_matches_the_sync_format() {
        let created = DateTime::from_timestamp(1_767_225_600, 0).unwrap();
        let mut r = SyncRecord::new(
            SyncRecordKind::Snippet,
            "A",
            2,
            created,
            "dev",
            false,
            Some(b"{}".to_vec()),
        );
        r.base_revision = Some(1);
        let json = serde_json::to_string(&r).unwrap();
        assert!(json.contains("\"modifiedAt\":788918400,"), "{json}");
        assert!(json.contains("\"payload\":\"e30=\"") && json.contains("\"deviceID\":\"dev\""));
        assert!(!json.contains("baseHash"));
        let back: SyncRecord = serde_json::from_str(&json).unwrap();
        assert_eq!(back, r);
        let frac: SyncRecord = serde_json::from_str(
            r#"{"kind":"folder","id":"x","revision":1,"modifiedAt":788918400.5,"deviceID":"a","deleted":true}"#,
        )
        .unwrap();
        assert_eq!(frac.modified_at.timestamp_subsec_millis(), 500);
        assert!(frac.payload.is_none());
    }
}
