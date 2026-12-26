//! Sync record APIs (schema v3): port of `SnippetStore+Sync.swift`. Rules, per record (kind + id); L = local
//! revision, S = local synced revision:
//! - Every local change bumps the record's revision and is journaled in `sync_log` by triggers. Changes applied from
//!   peers are not journaled (no echo); `local_changes` sends each record's current state with `base_revision = S`.
//! - S is the local revision last known to match the peers: set by `mark_synced` after an export (never moves
//!   backwards) and by `apply_remote`/`resolve_conflict`.
//! - apply_remote, in order:
//!   1. same content hash -> unchanged (L raised to the remote revision if lower, silently; S = max(L, remote)).
//!   2. no local record -> applied.
//!   3. L == S (unchanged since sync): remote revision < L -> older_ignored; remote revision > L and base >= L
//!      (author saw our version or a later one) -> applied; otherwise -> conflict.
//!   4. L != S (changed since sync): remote base == L (author saw our version) -> applied; remote revision <= S ->
//!      older_ignored; anything else, including no base from old clients -> conflict (local kept, remote stored).
//!
//! A snippet/folder that would break shortcut or folder-name rules becomes a conflict, never an overwrite.
//! Tombstones follow the same rules. Conflicts are deduplicated by (remote revision, content hash).

use crate::error::*;
use crate::rules;
use crate::store::{
    SnippetStore, date, int, is_null, ms, now, opt_text, text, trigger, trigger_str,
};
use crate::sync_types::*;
use crate::{apple_json, parse_uuid, uuid_string};
use chrono::{DateTime, Utc};
use keyloom_core::{Snippet, Trigger};
use rusqlite::params;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use uuid::Uuid;

/// Record payload JSON (docs/sync-format.md "Record payloads"): sorted keys, dates in milliseconds since 1970.
pub mod payload {
    use super::*;

    /// A payload that is not valid JSON of the expected shape.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct PayloadError;

    impl std::fmt::Display for PayloadError {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("unreadable payload")
        }
    }

    impl std::error::Error for PayloadError {}

    type Result<T> = std::result::Result<T, PayloadError>;

    fn date_ms(d: &DateTime<Utc>) -> Value {
        json!(d.timestamp_millis())
    }

    fn parse_date(v: Option<&Value>) -> Result<Option<DateTime<Utc>>> {
        match v {
            None | Some(Value::Null) => Ok(None),
            Some(v) => {
                let ms = v.as_f64().ok_or(PayloadError)?;
                if !ms.is_finite() || ms.abs() > 8.0e15 {
                    return Err(PayloadError);
                }
                DateTime::from_timestamp_micros((ms * 1000.0).round() as i64)
                    .map(Some)
                    .ok_or(PayloadError)
            }
        }
    }

    fn opt_string(o: &Map<String, Value>, k: &str) -> Result<Option<String>> {
        match o.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(s)) => Ok(Some(s.clone())),
            _ => Err(PayloadError),
        }
    }

    fn opt_bool(o: &Map<String, Value>, k: &str) -> Result<Option<bool>> {
        match o.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Bool(b)) => Ok(Some(*b)),
            _ => Err(PayloadError),
        }
    }

    fn opt_int(o: &Map<String, Value>, k: &str) -> Result<Option<i64>> {
        match o.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(v) => v
                .as_i64()
                .or_else(|| {
                    v.as_f64()
                        .filter(|f| f.fract() == 0.0 && f.abs() < 9.0e18)
                        .map(|f| f as i64)
                })
                .map(Some)
                .ok_or(PayloadError),
        }
    }

    fn opt_uuid(o: &Map<String, Value>, k: &str) -> Result<Option<Uuid>> {
        opt_string(o, k)?
            .map(|s| parse_uuid(&s).ok_or(PayloadError))
            .transpose()
    }

    fn object(bytes: &[u8]) -> Result<Map<String, Value>> {
        match serde_json::from_slice::<Value>(bytes) {
            Ok(Value::Object(o)) => Ok(o),
            _ => Err(PayloadError),
        }
    }

    /// Snippet JSON plus `folderID` (folder identities are synced; the `folder` name is informational).
    pub fn encode_snippet(s: &Snippet, folder_id: Option<&Uuid>) -> Vec<u8> {
        let mut o = Map::new();
        o.insert("id".into(), json!(uuid_string(&s.id)));
        o.insert("name".into(), json!(s.name));
        o.insert("shortcut".into(), json!(s.shortcut));
        o.insert("content".into(), json!(s.content));
        if let Some(d) = &s.description {
            o.insert("description".into(), json!(d));
        }
        if let Some(f) = &s.folder {
            o.insert("folder".into(), json!(f));
        }
        if let Some(id) = folder_id {
            o.insert("folderID".into(), json!(uuid_string(id)));
        }
        o.insert("isTemplate".into(), json!(s.is_template));
        o.insert("trigger".into(), json!(trigger_str(s.trigger)));
        o.insert("enabled".into(), json!(s.enabled));
        o.insert("createdAt".into(), date_ms(&s.created_at));
        o.insert("modifiedAt".into(), date_ms(&s.modified_at));
        o.insert("revision".into(), json!(s.revision));
        apple_json::encode(&Value::Object(o))
    }

    /// Lenient like Swift's `Snippet.init(from:)`: only `shortcut` and `content` are required.
    pub fn decode_snippet(bytes: &[u8]) -> Result<(Snippet, Option<Uuid>)> {
        let o = object(bytes)?;
        let shortcut = opt_string(&o, "shortcut")?.ok_or(PayloadError)?;
        let content = opt_string(&o, "content")?.ok_or(PayloadError)?;
        let created = parse_date(o.get("createdAt"))?.unwrap_or_else(now);
        let trigger = match opt_string(&o, "trigger")?.as_deref() {
            None => Trigger::Immediate,
            Some("immediate") => Trigger::Immediate,
            Some("delimiter") => Trigger::Delimiter,
            Some(_) => return Err(PayloadError),
        };
        let s = Snippet {
            id: opt_uuid(&o, "id")?.unwrap_or_else(Uuid::new_v4),
            name: opt_string(&o, "name")?.unwrap_or_else(|| shortcut.clone()),
            shortcut,
            content,
            description: opt_string(&o, "description")?,
            folder: opt_string(&o, "folder")?,
            folder_id: None,
            is_template: opt_bool(&o, "isTemplate")?.unwrap_or(false),
            trigger,
            enabled: opt_bool(&o, "enabled")?.unwrap_or(true),
            created_at: created,
            modified_at: parse_date(o.get("modifiedAt"))?.unwrap_or(created),
            revision: opt_int(&o, "revision")?.unwrap_or(1),
        };
        Ok((s, opt_uuid(&o, "folderID")?))
    }

    /// `{id, name, createdAt, modifiedAt, revision}`, all required.
    pub fn encode_folder(f: &keyloom_core::Folder) -> Vec<u8> {
        apple_json::encode(&json!({
            "id": uuid_string(&f.id), "name": f.name, "createdAt": date_ms(&f.created_at),
            "modifiedAt": date_ms(&f.modified_at), "revision": f.revision,
        }))
    }

    pub fn decode_folder(bytes: &[u8]) -> Result<keyloom_core::Folder> {
        let o = object(bytes)?;
        Ok(keyloom_core::Folder {
            id: opt_uuid(&o, "id")?.ok_or(PayloadError)?,
            name: opt_string(&o, "name")?.ok_or(PayloadError)?,
            created_at: parse_date(o.get("createdAt"))?.ok_or(PayloadError)?,
            modified_at: parse_date(o.get("modifiedAt"))?.ok_or(PayloadError)?,
            revision: opt_int(&o, "revision")?.ok_or(PayloadError)?,
        })
    }

    /// `{name, value, sensitive?}`; `sensitive` is an extra key so a sensitive variable stays sensitive elsewhere.
    pub fn encode_variable(name: &str, value: &str, sensitive: Option<bool>) -> Vec<u8> {
        let mut o = Map::new();
        o.insert("name".into(), json!(name));
        o.insert("value".into(), json!(value));
        if let Some(s) = sensitive {
            o.insert("sensitive".into(), json!(s));
        }
        apple_json::encode(&Value::Object(o))
    }

    /// (name, value, sensitive).
    pub fn decode_variable(bytes: &[u8]) -> Result<(String, String, Option<bool>)> {
        let o = object(bytes)?;
        Ok((
            opt_string(&o, "name")?.ok_or(PayloadError)?,
            opt_string(&o, "value")?.ok_or(PayloadError)?,
            opt_bool(&o, "sensitive")?,
        ))
    }
}

fn unreadable(r: &SyncRecord) -> StoreError {
    StoreError::Invalid(format!("{} {}: unreadable payload", r.kind.as_str(), r.id))
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

impl SnippetStore {
    /// This database's sync identity (`meta.device_id`).
    pub fn sync_device_id(&self) -> &str {
        &self.device_id
    }

    pub fn sync_device_name(&self) -> Result<Option<String>> {
        self.scalar_text("SELECT value FROM meta WHERE key = 'sync_device_name'", [])
    }

    pub fn set_sync_device_name(&self, name: &str) -> Result<()> {
        let trimmed = rules::prefix(rules::trim(name), rules::MAX_NAME_LENGTH);
        self.transaction(|| {
            self.run(
                "INSERT INTO meta (key, value) VALUES ('sync_device_name', ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                [trimmed.as_str()],
            )
        })
    }

    // MARK: outgoing

    pub fn latest_local_sequence(&self) -> Result<i64> {
        Ok(self
            .scalar_int("SELECT COALESCE(MAX(seq), 0) FROM sync_log", [])?
            .unwrap_or(0))
    }

    /// Local changes journaled after `sequence`, one entry per record (its current state), in journal order. Pass
    /// the last returned sequence as the next `after`. Records no longer syncable (a variable whose sync was turned
    /// off) are skipped, in SQL so they don't use up `limit` (a batch of only skipped rows would stall the push).
    pub fn local_changes(&self, after: i64, limit: i64) -> Result<Vec<(i64, SyncRecord)>> {
        let rows = self.query(
            "SELECT kind, record_id, MAX(seq) AS last FROM sync_log WHERE seq > ?
              AND NOT (kind = 'variable' AND record_id IN (SELECT name FROM variables WHERE synced = 0 OR sensitive = 1))
            GROUP BY kind, record_id ORDER BY last LIMIT ?",
            params![after, limit.max(1)],
            |r| (text(r, 0), text(r, 1), int(r, 2)),
        )?;
        let mut out = Vec::new();
        for (kind, id, seq) in rows {
            let Some(k) = SyncRecordKind::parse(&kind) else {
                continue;
            };
            let Some(mut record) = self.local_record(k, &id, true)? else {
                continue;
            };
            if let Some((rev, hash)) = self.sync_state(k, &id)? {
                record.base_revision = Some(rev);
                record.base_hash = Some(hash);
            }
            out.push((seq, record));
        }
        Ok(out)
    }

    /// Records that `record` (as exported or applied) now matches the peers. Never moves the synced revision
    /// backwards, so marking an older re-delivered record can't make an unchanged local copy look edited.
    pub fn mark_synced(&self, record: &SyncRecord) -> Result<()> {
        let hash = Self::content_hash(record)?;
        self.transaction(|| {
            self.run(
                "INSERT INTO sync_state (kind, record_id, synced_revision, synced_hash) VALUES (?, ?, ?, ?)
                ON CONFLICT(kind, record_id) DO UPDATE SET synced_revision = excluded.synced_revision, synced_hash = excluded.synced_hash
                WHERE excluded.synced_revision > synced_revision",
                params![record.kind.as_str(), record.id, record.revision, hash],
            )
        })
    }

    // MARK: incoming

    pub fn apply_remote(&self, remote: &SyncRecord) -> Result<SyncApplyResult> {
        let remote = Self::normalized(remote)?;
        let remote_hash = Self::content_hash(&remote)?;
        self.transaction(|| {
            let local = self.local_record(remote.kind, &remote.id, false)?;
            if let Some(local) = &local {
                if Self::content_hash(local)? == remote_hash {
                    if remote.revision > local.revision {
                        self.applying_guard(|| {
                            self.set_revision(remote.kind, &remote.id, remote.revision, false)
                        })?;
                    }
                    self.set_sync_state(
                        remote.kind,
                        &remote.id,
                        local.revision.max(remote.revision),
                        &remote_hash,
                    )?;
                    return Ok(SyncApplyResult::Unchanged);
                }
                let state = self.sync_state(remote.kind, &remote.id)?;
                let synced = state.as_ref().map(|s| s.0);
                // `base == L` means "the author saw our version" only if the content matches as well: revision numbers
                // collide across devices. Unchanged since sync: compare with what we agreed on; changed: with the
                // current local content. Both are comma-separated lists after a resolution acknowledged a fork.
                let expected: Vec<String> = if synced == Some(local.revision) {
                    state
                        .as_ref()
                        .map(|s| s.1.split(',').map(str::to_string).collect())
                        .unwrap_or_default()
                } else {
                    vec![Self::content_hash(local)?]
                };
                let saw_ours = remote
                    .base_hash
                    .as_ref()
                    .is_none_or(|h| h.split(',').any(|x| expected.iter().any(|e| e == x)));
                if synced == Some(local.revision) {
                    if remote.revision < local.revision {
                        return Ok(SyncApplyResult::OlderIgnored);
                    }
                    // Newer, but only safe if its author had seen our version (or a later one).
                    let safe = remote.revision > local.revision
                        && remote.base_revision.is_some_and(|b| {
                            b > local.revision || (b == local.revision && saw_ours)
                        });
                    if !safe {
                        return self.record_conflict(Some(local), &remote, &remote_hash);
                    }
                } else if !(remote.base_revision == Some(local.revision)
                    && remote.revision > local.revision
                    && saw_ours)
                {
                    // Local changed since sync: apply only a record built on our current version.
                    if synced.is_some_and(|s| remote.revision <= s) {
                        return Ok(SyncApplyResult::OlderIgnored);
                    }
                    return self.record_conflict(Some(local), &remote, &remote_hash);
                }
            }
            if self.clash_problem(&remote)?.is_some() {
                return self.record_conflict(local.as_ref(), &remote, &remote_hash);
            }
            self.applying_guard(|| {
                self.write(
                    &remote,
                    remote.revision,
                    &remote.modified_at,
                    &remote.device_id,
                )
            })?;
            self.set_sync_state(remote.kind, &remote.id, remote.revision, &remote_hash)?;
            Ok(SyncApplyResult::Applied)
        })
    }

    // MARK: conflicts

    /// Unresolved conflicts, oldest first.
    pub fn conflicts(&self) -> Result<Vec<SyncConflict>> {
        let rows = self.query(
            "SELECT id, kind, record_id, local_json, remote_json, detected_at FROM sync_conflicts WHERE resolved = 0 ORDER BY detected_at, rowid",
            [],
            |r| (text(r, 0), text(r, 1), text(r, 2), opt_text(r, 3), opt_text(r, 4), int(r, 5)),
        )?;
        Ok(rows
            .into_iter()
            .filter_map(|(id, kind, record_id, local, remote, at)| {
                let remote: SyncRecord = serde_json::from_str(remote.as_deref()?).ok()?;
                Some(SyncConflict {
                    id: parse_uuid(&id)?,
                    kind: SyncRecordKind::parse(&kind)?,
                    record_id,
                    local: local.and_then(|l| serde_json::from_str(&l).ok()),
                    remote,
                    detected_at: date(at),
                })
            })
            .collect())
    }

    /// KeepLocal: the local version wins and is re-sent with a revision above the remote one.
    /// KeepRemote: the remote content is written as a new local edit (revision above both), so it reaches every
    ///   peer; fails with `Conflict` if its shortcut clashes with another local snippet (fix that first).
    /// KeepBoth (snippets only): KeepLocal, plus a copy of the remote snippet with a new id, a generated unique
    ///   shortcut (`conflict-xxxxxxxx`, delimiter trigger) and `enabled = false`, named "… (conflict copy)". A remote
    ///   tombstone has nothing to copy, so KeepBoth equals KeepLocal.
    /// The stored copies of both versions are erased once resolved.
    pub fn resolve_conflict(&self, id: &Uuid, resolution: SyncConflictResolution) -> Result<()> {
        let Some(conflict) = self.conflicts()?.into_iter().find(|c| c.id == *id) else {
            return Err(StoreError::NotFound(format!(
                "conflict {}",
                uuid_string(id)
            )));
        };
        let remote = conflict.remote;
        if resolution == SyncConflictResolution::KeepBoth && remote.kind != SyncRecordKind::Snippet
        {
            return Err(StoreError::Invalid(
                "keep both is only available for snippets".into(),
            ));
        }
        self.transaction(|| {
            let local = self.local_record(remote.kind, &remote.id, false)?;
            let next = local.as_ref().map_or(0, |l| l.revision).max(remote.revision) + 1;
            match resolution {
                SyncConflictResolution::KeepLocal | SyncConflictResolution::KeepBoth => {
                    if local.is_some() {
                        self.set_revision(remote.kind, &remote.id, next, true)?;
                    }
                    if resolution == SyncConflictResolution::KeepBoth && !remote.deleted {
                        self.insert_conflict_copy(&remote)?;
                    }
                }
                SyncConflictResolution::KeepRemote => {
                    if let Some(problem) = self.clash_problem(&remote)? {
                        return Err(StoreError::Conflict(problem));
                    }
                    if local.is_none() && remote.deleted {
                        self.applying_guard(|| self.write(&remote, remote.revision, &remote.modified_at, &remote.device_id))?;
                    } else {
                        self.write(&remote, next, &now(), &self.device_id)?;
                    }
                }
            }
            // The user has now seen the remote version: what we send next is built on it, so its author (and anyone
            // holding it) applies our resolution instead of reporting a new conflict (no ping-pong between devices).
            // Both sides of the fork are acknowledged: devices holding either version accept it (see `base_hash`).
            if local.is_some() || resolution == SyncConflictResolution::KeepRemote {
                let old = self.sync_state(remote.kind, &remote.id)?;
                let hashes: Vec<String> =
                    old.as_ref().map(|o| o.1.clone()).into_iter().chain([Self::content_hash(&remote)?]).collect();
                self.set_sync_state(
                    remote.kind,
                    &remote.id,
                    old.as_ref().map_or(0, |o| o.0).max(remote.revision),
                    &hashes.join(","),
                )?;
            }
            self.run(
                "UPDATE sync_conflicts SET resolved = 1, local_json = NULL, remote_json = NULL WHERE id = ?",
                [uuid_string(id)],
            )
        })
    }

    // MARK: peers

    pub fn peers(&self) -> Result<Vec<SyncPeer>> {
        self.query(
            "SELECT p.device_id, p.name, p.last_sequence, p.last_seen, p.removed, COALESCE(CAST(m.value AS INTEGER), 0) FROM sync_peers p
            LEFT JOIN meta m ON m.key = 'sync_peer_epoch.' || p.device_id ORDER BY p.name COLLATE NOCASE, p.device_id",
            [],
            |r| SyncPeer {
                device_id: text(r, 0),
                name: text(r, 1),
                last_sequence: int(r, 2),
                last_seen: if is_null(r, 3) { None } else { Some(date(int(r, 3))) },
                removed: int(r, 4) != 0,
                key_epoch: int(r, 5).clamp(0, u32::MAX as i64) as u32,
            },
        )
    }

    /// Inserts or updates a peer. `last_sequence` and `key_epoch` never move backwards and a removed peer stays
    /// removed (replay protection). `key_epoch` is kept in `meta` (`sync_peer_epoch.<device id>`).
    pub fn upsert_peer(&self, peer: &SyncPeer) -> Result<()> {
        if !Self::is_valid_device_id(&peer.device_id) {
            return Err(StoreError::Invalid("invalid device id".into()));
        }
        self.transaction(|| {
            self.run(
                "INSERT INTO sync_peers (device_id, name, last_sequence, last_seen, removed) VALUES (?, ?, ?, ?, ?)
                ON CONFLICT(device_id) DO UPDATE SET name = excluded.name, last_sequence = max(last_sequence, excluded.last_sequence),
                  last_seen = excluded.last_seen, removed = max(removed, excluded.removed)",
                params![
                    peer.device_id,
                    rules::prefix(&peer.name, rules::MAX_NAME_LENGTH),
                    peer.last_sequence,
                    peer.last_seen.as_ref().map(ms),
                    peer.removed as i64
                ],
            )?;
            if peer.key_epoch > 0 {
                self.run(
                    "INSERT INTO meta (key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value
                    WHERE CAST(excluded.value AS INTEGER) > CAST(meta.value AS INTEGER)",
                    params![format!("sync_peer_epoch.{}", peer.device_id), peer.key_epoch.to_string()],
                )?;
            }
            Ok(())
        })
    }

    /// Marks a peer removed. The row (and its last sequence) is kept so its old bundles stay rejected.
    pub fn remove_peer(&self, device_id: &str) -> Result<()> {
        self.transaction(|| {
            self.run(
                "UPDATE sync_peers SET removed = 1 WHERE device_id = ?",
                [device_id],
            )?;
            if self.changes()? == 0 {
                return Err(StoreError::NotFound(format!("peer {device_id}")));
            }
            Ok(())
        })
    }

    /// Device ids are `[A-Za-z0-9_-]{1,64}` (local ones are 32 lowercase hex characters, from migration v1).
    pub fn is_valid_device_id(id: &str) -> bool {
        (1..=64).contains(&id.len())
            && id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
    }

    // MARK: hashing and validation

    /// What the user sees of a record (not its revision, timestamps or device), canonical JSON → SHA-256 hex.
    pub fn content_hash(r: &SyncRecord) -> Result<String> {
        let canonical = if r.deleted {
            format!("{{\"deleted\":true,\"kind\":\"{}\"}}", r.kind.as_str()).into_bytes()
        } else {
            let Some(bytes) = &r.payload else {
                return Err(StoreError::Invalid(format!(
                    "{} {}: missing payload",
                    r.kind.as_str(),
                    r.id
                )));
            };
            match r.kind {
                SyncRecordKind::Snippet => {
                    let (s, folder_id) =
                        payload::decode_snippet(bytes).map_err(|_| unreadable(r))?;
                    let mut o = Map::new();
                    o.insert("name".into(), json!(s.name));
                    o.insert("shortcut".into(), json!(s.shortcut));
                    o.insert("content".into(), json!(s.content));
                    if let Some(d) = s.description {
                        o.insert("description".into(), json!(d));
                    }
                    if let Some(f) = folder_id {
                        o.insert("folderID".into(), json!(uuid_string(&f)));
                    }
                    o.insert("isTemplate".into(), json!(s.is_template));
                    o.insert("trigger".into(), json!(trigger_str(s.trigger)));
                    o.insert("enabled".into(), json!(s.enabled));
                    apple_json::encode(&Value::Object(o))
                }
                SyncRecordKind::Folder => {
                    let f = payload::decode_folder(bytes).map_err(|_| unreadable(r))?;
                    apple_json::encode(&json!({ "name": f.name }))
                }
                SyncRecordKind::Variable => {
                    let (name, value, sensitive) =
                        payload::decode_variable(bytes).map_err(|_| unreadable(r))?;
                    payload::encode_variable(&name, &value, Some(sensitive.unwrap_or(false)))
                }
            }
        };
        Ok(sha256_hex(&canonical))
    }

    /// Validates the envelope and payload of an incoming record and canonicalises its id.
    pub(crate) fn normalized(r: &SyncRecord) -> Result<SyncRecord> {
        let mut r = r.clone();
        let kind = r.kind.as_str();
        if r.revision < 1 {
            return Err(StoreError::Invalid(format!(
                "{kind} {}: revision must be ≥ 1",
                r.id
            )));
        }
        if !Self::is_valid_device_id(&r.device_id) {
            return Err(StoreError::Invalid(format!(
                "{kind} {}: invalid device id",
                r.id
            )));
        }
        match r.kind {
            SyncRecordKind::Snippet | SyncRecordKind::Folder => {
                let Some(id) = parse_uuid(&r.id) else {
                    return Err(StoreError::Invalid(format!("invalid {kind} id {}", r.id)));
                };
                r.id = uuid_string(&id);
            }
            SyncRecordKind::Variable => {
                if !rules::is_valid_template_name(&r.id) {
                    return Err(StoreError::Invalid(format!(
                        "invalid variable name “{}”",
                        r.id
                    )));
                }
            }
        }
        if r.deleted {
            r.payload = None;
            return Ok(r);
        }
        let Some(bytes) = &r.payload else {
            return Err(StoreError::Invalid(format!(
                "{kind} {}: missing payload",
                r.id
            )));
        };
        match r.kind {
            SyncRecordKind::Snippet => {
                let (s, _) = payload::decode_snippet(bytes).map_err(|_| unreadable(&r))?;
                if uuid_string(&s.id) != r.id {
                    return Err(StoreError::Invalid(
                        "snippet payload id doesn't match record id".into(),
                    ));
                }
                rules::validate(&s)
                    .map_err(|e| StoreError::Invalid(format!("{}: {}", s.shortcut, e)))?;
                if s.is_template
                    && keyloom_templates::TemplateCompiler::compile(&s.content).is_err()
                {
                    return Err(StoreError::Invalid(format!(
                        "{}: invalid template",
                        s.shortcut
                    )));
                }
            }
            SyncRecordKind::Folder => {
                let f = payload::decode_folder(bytes).map_err(|_| unreadable(&r))?;
                if uuid_string(&f.id) != r.id {
                    return Err(StoreError::Invalid(
                        "folder payload id doesn't match record id".into(),
                    ));
                }
                if let Some(p) = rules::folder_name_problem(&f.name) {
                    return Err(StoreError::Invalid(p));
                }
            }
            SyncRecordKind::Variable => {
                let (name, value, _) =
                    payload::decode_variable(bytes).map_err(|_| unreadable(&r))?;
                if name != r.id {
                    return Err(StoreError::Invalid(
                        "variable payload name doesn't match record id".into(),
                    ));
                }
                Self::check_variable(&name, Some(&value))?;
            }
        }
        Ok(r)
    }

    // MARK: private helpers

    /// The record's current local state (tombstones included). `syncable_only` skips variables not marked synced and
    /// sensitive ones (they never leave the device, S-18).
    pub(crate) fn local_record(
        &self,
        kind: SyncRecordKind,
        id: &str,
        syncable_only: bool,
    ) -> Result<Option<SyncRecord>> {
        let rows = match kind {
            SyncRecordKind::Snippet => self.query(
                "SELECT s.id, s.name, s.shortcut, s.content, s.description, f.name, s.trigger, s.enabled, s.created_at, s.modified_at, s.revision,
                  s.folder_id, s.is_template, s.device_id, s.deleted
                FROM snippets s LEFT JOIN folders f ON f.id = s.folder_id AND f.deleted = 0 WHERE s.id = ?",
                [id],
                |r| {
                    let s = Self::snippet_from_row(r);
                    let deleted = int(r, 14) != 0;
                    let payload = (!deleted).then(|| payload::encode_snippet(&s, s.folder_id.as_ref()));
                    Some(SyncRecord::new(kind, id, s.revision, s.modified_at, text(r, 13), deleted, payload))
                },
            )?,
            SyncRecordKind::Folder => self.query(
                "SELECT id, name, created_at, modified_at, revision, device_id, deleted FROM folders WHERE id = ?",
                [id],
                |r| {
                    let f = keyloom_core::Folder {
                        id: parse_uuid(&text(r, 0)).unwrap_or_else(Uuid::new_v4),
                        name: text(r, 1),
                        created_at: date(int(r, 2)),
                        modified_at: date(int(r, 3)),
                        revision: int(r, 4),
                    };
                    let deleted = int(r, 6) != 0;
                    let payload = (!deleted).then(|| payload::encode_folder(&f));
                    Some(SyncRecord::new(kind, id, f.revision, f.modified_at, text(r, 5), deleted, payload))
                },
            )?,
            SyncRecordKind::Variable => self.query(
                "SELECT name, value, sensitive, modified_at, revision, device_id, deleted, synced FROM variables WHERE name = ?",
                [id],
                |r| {
                    if syncable_only && (int(r, 7) == 0 || int(r, 2) != 0) {
                        return None;
                    }
                    let deleted = int(r, 6) != 0;
                    let payload = (!deleted).then(|| payload::encode_variable(&text(r, 0), &text(r, 1), Some(int(r, 2) != 0)));
                    Some(SyncRecord::new(kind, id, int(r, 4), date(int(r, 3)), text(r, 5), deleted, payload))
                },
            )?,
        };
        Ok(rows.into_iter().next().flatten())
    }

    /// Runs `body` with the journal triggers silenced. Must be inside a transaction, so no other connection ever sees
    /// the marker and a rollback removes it.
    pub(crate) fn applying_guard(&self, body: impl FnOnce() -> Result<()>) -> Result<()> {
        assert!(
            self.in_transaction.get(),
            "applying_guard needs an open transaction"
        );
        self.run(
            "INSERT OR REPLACE INTO meta (key, value) VALUES ('sync_applying', '1')",
            [],
        )?;
        let r = body();
        let _ = self.run("DELETE FROM meta WHERE key = 'sync_applying'", []);
        r
    }

    /// (synced revision, synced hash).
    pub(crate) fn sync_state(
        &self,
        kind: SyncRecordKind,
        id: &str,
    ) -> Result<Option<(i64, String)>> {
        Ok(self
            .query(
                "SELECT synced_revision, synced_hash FROM sync_state WHERE kind = ? AND record_id = ?",
                params![kind.as_str(), id],
                |r| (int(r, 0), text(r, 1)),
            )?
            .into_iter()
            .next())
    }

    fn set_sync_state(
        &self,
        kind: SyncRecordKind,
        id: &str,
        revision: i64,
        hash: &str,
    ) -> Result<()> {
        self.run(
            "INSERT INTO sync_state (kind, record_id, synced_revision, synced_hash) VALUES (?, ?, ?, ?)
            ON CONFLICT(kind, record_id) DO UPDATE SET synced_revision = excluded.synced_revision, synced_hash = excluded.synced_hash",
            params![kind.as_str(), id, revision, hash],
        )
    }

    fn table(kind: SyncRecordKind) -> (&'static str, &'static str) {
        match kind {
            SyncRecordKind::Snippet => ("snippets", "id"),
            SyncRecordKind::Folder => ("folders", "id"),
            SyncRecordKind::Variable => ("variables", "name"),
        }
    }

    /// `bump`: a local edit (new modified_at and device, journaled unless guarded).
    fn set_revision(
        &self,
        kind: SyncRecordKind,
        id: &str,
        revision: i64,
        bump: bool,
    ) -> Result<()> {
        let (table, key) = Self::table(kind);
        if bump {
            self.run(
                &format!("UPDATE {table} SET revision = ?, modified_at = ?, device_id = ? WHERE {key} = ?"),
                params![revision, ms(&now()), self.device_id, id],
            )
        } else {
            self.run(
                &format!("UPDATE {table} SET revision = ? WHERE {key} = ?"),
                params![revision, id],
            )
        }
    }

    /// Why writing `r` would break a local uniqueness rule (shortcut conflicts, folder names), or None.
    fn clash_problem(&self, r: &SyncRecord) -> Result<Option<String>> {
        let (false, Some(bytes)) = (r.deleted, &r.payload) else {
            return Ok(None);
        };
        match r.kind {
            SyncRecordKind::Snippet => {
                let (s, _) = payload::decode_snippet(bytes).map_err(|_| unreadable(r))?;
                let mut entries = self.query(
                    "SELECT shortcut, trigger FROM snippets WHERE deleted = 0 AND id != ?",
                    [&r.id],
                    |row| (text(row, 0), trigger(&text(row, 1))),
                )?;
                entries.push((s.shortcut.clone(), s.trigger));
                let focus = HashSet::from([s.shortcut]);
                Ok(rules::conflicts(&entries, Some(&focus))
                    .first()
                    .map(|c| c.to_string()))
            }
            SyncRecordKind::Folder => {
                let f = payload::decode_folder(bytes).map_err(|_| unreadable(r))?;
                let name = rules::trim(&f.name);
                let taken = self
                    .scalar_int(
                        "SELECT 1 FROM folders WHERE deleted = 0 AND name = ? COLLATE NOCASE AND id != ?",
                        params![name, r.id],
                    )?
                    .is_some();
                Ok(taken.then(|| format!("a folder named “{name}” already exists")))
            }
            SyncRecordKind::Variable => Ok(None),
        }
    }

    /// Stores `remote` as a conflict (deduplicated: the same remote version is recorded once; once resolved, a
    /// re-delivery of it is ignored).
    fn record_conflict(
        &self,
        local: Option<&SyncRecord>,
        remote: &SyncRecord,
        hash: &str,
    ) -> Result<SyncApplyResult> {
        let existing = self
            .query(
                "SELECT id, resolved FROM sync_conflicts WHERE kind = ? AND record_id = ? AND remote_revision = ? AND remote_hash = ?",
                params![remote.kind.as_str(), remote.id, remote.revision, hash],
                |r| (text(r, 0), int(r, 1) != 0),
            )?
            .into_iter()
            .next();
        if let Some((id, resolved)) = existing {
            if resolved {
                return Ok(SyncApplyResult::OlderIgnored);
            }
            if let Some(id) = parse_uuid(&id) {
                return Ok(SyncApplyResult::Conflict(id));
            }
        }
        let id = Uuid::new_v4();
        let encode = |r: &SyncRecord| {
            serde_json::to_string(r)
                .map_err(|e| StoreError::Invalid(format!("cannot encode a sync record: {e}")))
        };
        let local_json = local.map(encode).transpose()?;
        self.run(
            "INSERT INTO sync_conflicts (id, kind, record_id, local_json, remote_json, remote_revision, remote_hash, detected_at)
            VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
            params![
                uuid_string(&id),
                remote.kind.as_str(),
                remote.id,
                local_json,
                encode(remote)?,
                remote.revision,
                hash,
                ms(&now())
            ],
        )?;
        Ok(SyncApplyResult::Conflict(id))
    }

    /// Writes a record's content (upsert or tombstone) with the given envelope. Callers check clashes first.
    fn write(
        &self,
        r: &SyncRecord,
        revision: i64,
        modified_at: &DateTime<Utc>,
        device: &str,
    ) -> Result<()> {
        let at = ms(modified_at);
        let bytes = r.payload.as_deref().unwrap_or_default();
        match (r.kind, r.deleted) {
            (SyncRecordKind::Snippet, true) => self.run(
                "INSERT INTO snippets (id, name, shortcut, content, created_at, modified_at, revision, device_id, deleted) VALUES (?, '', '', '', ?, ?, ?, ?, 1)
                ON CONFLICT(id) DO UPDATE SET deleted = 1, name = '', content = '', description = NULL, folder = NULL, folder_id = NULL,
                  revision = excluded.revision, modified_at = excluded.modified_at, device_id = excluded.device_id",
                params![r.id, at, at, revision, device],
            ),
            (SyncRecordKind::Snippet, false) => {
                let (s, folder_id) = payload::decode_snippet(bytes).map_err(|_| unreadable(r))?;
                // A folder that hasn't arrived (or was deleted here) leaves the snippet unfiled.
                let folder_id = match folder_id.map(|f| uuid_string(&f)) {
                    Some(f) if self.scalar_int("SELECT 1 FROM folders WHERE deleted = 0 AND id = ?", [&f])?.is_some() => Some(f),
                    _ => None,
                };
                self.run(
                    "INSERT INTO snippets (id, name, shortcut, content, description, folder_id, is_template, trigger, enabled, created_at, modified_at,
                      revision, device_id, deleted) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0)
                    ON CONFLICT(id) DO UPDATE SET name = excluded.name, shortcut = excluded.shortcut, content = excluded.content,
                      description = excluded.description, folder = NULL, folder_id = excluded.folder_id, is_template = excluded.is_template,
                      trigger = excluded.trigger, enabled = excluded.enabled, modified_at = excluded.modified_at, revision = excluded.revision,
                      device_id = excluded.device_id, deleted = 0",
                    params![
                        r.id,
                        s.name,
                        s.shortcut,
                        s.content,
                        s.description,
                        folder_id,
                        s.is_template as i64,
                        trigger_str(s.trigger),
                        s.enabled as i64,
                        ms(&s.created_at),
                        at,
                        revision,
                        device
                    ],
                )
            }
            (SyncRecordKind::Folder, true) => {
                // The peer's snippet edits that unfiled these snippets arrive as their own records; don't bump them.
                self.run("UPDATE snippets SET folder_id = NULL WHERE folder_id = ?", [&r.id])?;
                self.run(
                    "INSERT INTO folders (id, name, created_at, modified_at, revision, device_id, deleted) VALUES (?, '', ?, ?, ?, ?, 1)
                    ON CONFLICT(id) DO UPDATE SET deleted = 1, revision = excluded.revision, modified_at = excluded.modified_at, device_id = excluded.device_id",
                    params![r.id, at, at, revision, device],
                )
            }
            (SyncRecordKind::Folder, false) => {
                let f = payload::decode_folder(bytes).map_err(|_| unreadable(r))?;
                self.run(
                    "INSERT INTO folders (id, name, created_at, modified_at, revision, device_id, deleted) VALUES (?, ?, ?, ?, ?, ?, 0)
                    ON CONFLICT(id) DO UPDATE SET name = excluded.name, modified_at = excluded.modified_at, revision = excluded.revision,
                      device_id = excluded.device_id, deleted = 0",
                    params![r.id, rules::trim(&f.name), ms(&f.created_at), at, revision, device],
                )
            }
            (SyncRecordKind::Variable, true) => self.run(
                "INSERT INTO variables (name, value, modified_at, synced, revision, device_id, deleted) VALUES (?, '', ?, 1, ?, ?, 1)
                ON CONFLICT(name) DO UPDATE SET value = '', deleted = 1, synced = 1, modified_at = excluded.modified_at,
                  revision = excluded.revision, device_id = excluded.device_id",
                params![r.id, at, revision, device],
            ),
            (SyncRecordKind::Variable, false) => {
                let (_, value, sensitive) = payload::decode_variable(bytes).map_err(|_| unreadable(r))?;
                // Sensitive is this device's choice (peers never send sensitive variables): a remote update must not
                // clear it, or the variable would start syncing and enter backups again.
                self.run(
                    "INSERT INTO variables (name, value, modified_at, synced, sensitive, revision, device_id, deleted) VALUES (?, ?, ?, 1, ?, ?, ?, 0)
                    ON CONFLICT(name) DO UPDATE SET value = excluded.value, synced = 1, sensitive = MAX(variables.sensitive, excluded.sensitive), modified_at = excluded.modified_at,
                      revision = excluded.revision, device_id = excluded.device_id, deleted = 0",
                    params![r.id, value, at, (sensitive == Some(true)) as i64, revision, device],
                )
            }
        }
    }

    /// KeepBoth: the remote snippet as a new, disabled local snippet under a shortcut that clashes with nothing.
    fn insert_conflict_copy(&self, remote: &SyncRecord) -> Result<()> {
        let bytes = remote.payload.as_deref().unwrap_or_default();
        let (mut s, _) = payload::decode_snippet(bytes).map_err(|_| unreadable(remote))?;
        s.id = Uuid::new_v4();
        s.name = rules::prefix(&s.name, rules::MAX_NAME_LENGTH - 16) + " (conflict copy)";
        s.enabled = false;
        s.trigger = Trigger::Delimiter;
        s.revision = 1;
        s.created_at = now();
        s.modified_at = s.created_at;
        s.folder = None;
        s.folder_id = None;
        for _ in 0..20 {
            let id = uuid_string(&Uuid::new_v4()).to_lowercase();
            s.shortcut = format!("conflict-{}", &id[..8]);
            if self.check_conflicts(&s, None).is_ok() {
                self.validate(&s)?;
                return self.insert_row(&s);
            }
        }
        Err(StoreError::Conflict(
            "couldn't find a free shortcut for the conflict copy".into(),
        ))
    }
}
