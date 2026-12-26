//! The sync engine (port of `SyncEngine.swift` and `SnippetStore+SyncDatabase.swift`): one `sync_once()` pulls every
//! peer's new bundles, then pushes local changes. The app runs it from one background thread, on watcher events, at
//! launch and on "Sync Now". The agent never syncs.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard};

use chrono::{DateTime, Utc};
use keyloom_storage::{
    SnippetStore, StoreError, SyncApplyResult, SyncConflict, SyncConflictResolution, SyncPeer,
    SyncRecord, SyncRecordKind,
};
use unicode_segmentation::UnicodeSegmentation;
use uuid::Uuid;

use crate::crypto::{SyncBundle, SyncKeyring, SyncManifest};
use crate::error::{SyncError, SyncLimits, is_valid_sync_device_id};
use crate::keystore::SyncKeyStore;
use crate::password::SyncPassword;
use crate::transport::SyncTransport;

/// What the engine needs from the database. `SnippetStore` implements it (keyloom-storage owns the semantics: change
/// journal, last-writer-wins by revision, conflict when both sides changed since the last sync).
pub trait SyncDatabase {
    fn sync_device_id(&self) -> String;
    fn local_changes(&self, after: i64, limit: usize) -> Result<Vec<(i64, SyncRecord)>, SyncError>;
    fn latest_local_sequence(&self) -> Result<i64, SyncError>;
    fn apply_remote(&self, record: &SyncRecord) -> Result<SyncApplyResult, SyncError>;
    fn mark_synced(&self, record: &SyncRecord) -> Result<(), SyncError>;
    fn conflicts(&self) -> Result<Vec<SyncConflict>, SyncError>;
    fn resolve_conflict(
        &self,
        id: &Uuid,
        resolution: SyncConflictResolution,
    ) -> Result<(), SyncError>;
    fn peers(&self) -> Result<Vec<SyncPeer>, SyncError>;
    fn upsert_peer(&self, peer: &SyncPeer) -> Result<(), SyncError>;
    fn remove_peer(&self, device_id: &str) -> Result<(), SyncError>;
}

/// Swift wraps a non-sync error as `.database("<type>: <description>")`.
fn db(e: StoreError) -> SyncError {
    SyncError::Database(format!("StoreError: {e}"))
}

// SnippetStore already implements every requirement (keyloom-storage, sync.rs).
impl SyncDatabase for SnippetStore {
    fn sync_device_id(&self) -> String {
        SnippetStore::sync_device_id(self).to_string()
    }
    fn local_changes(&self, after: i64, limit: usize) -> Result<Vec<(i64, SyncRecord)>, SyncError> {
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        SnippetStore::local_changes(self, after, limit).map_err(db)
    }
    fn latest_local_sequence(&self) -> Result<i64, SyncError> {
        SnippetStore::latest_local_sequence(self).map_err(db)
    }
    fn apply_remote(&self, record: &SyncRecord) -> Result<SyncApplyResult, SyncError> {
        SnippetStore::apply_remote(self, record).map_err(db)
    }
    fn mark_synced(&self, record: &SyncRecord) -> Result<(), SyncError> {
        SnippetStore::mark_synced(self, record).map_err(db)
    }
    fn conflicts(&self) -> Result<Vec<SyncConflict>, SyncError> {
        SnippetStore::conflicts(self).map_err(db)
    }
    fn resolve_conflict(
        &self,
        id: &Uuid,
        resolution: SyncConflictResolution,
    ) -> Result<(), SyncError> {
        SnippetStore::resolve_conflict(self, id, resolution).map_err(db)
    }
    fn peers(&self) -> Result<Vec<SyncPeer>, SyncError> {
        SnippetStore::peers(self).map_err(db)
    }
    fn upsert_peer(&self, peer: &SyncPeer) -> Result<(), SyncError> {
        SnippetStore::upsert_peer(self, peer).map_err(db)
    }
    fn remove_peer(&self, device_id: &str) -> Result<(), SyncError> {
        SnippetStore::remove_peer(self, device_id).map_err(db)
    }
}

/// Swift's `SyncDatabase` is a class protocol (shared by reference); these let a store be shared the same way.
macro_rules! forward_database {
    ($($ptr:ident),*) => {$(
        impl<T: SyncDatabase + ?Sized> SyncDatabase for $ptr<T> {
            fn sync_device_id(&self) -> String { (**self).sync_device_id() }
            fn local_changes(&self, after: i64, limit: usize) -> Result<Vec<(i64, SyncRecord)>, SyncError> {
                (**self).local_changes(after, limit)
            }
            fn latest_local_sequence(&self) -> Result<i64, SyncError> { (**self).latest_local_sequence() }
            fn apply_remote(&self, record: &SyncRecord) -> Result<SyncApplyResult, SyncError> {
                (**self).apply_remote(record)
            }
            fn mark_synced(&self, record: &SyncRecord) -> Result<(), SyncError> { (**self).mark_synced(record) }
            fn conflicts(&self) -> Result<Vec<SyncConflict>, SyncError> { (**self).conflicts() }
            fn resolve_conflict(&self, id: &Uuid, resolution: SyncConflictResolution) -> Result<(), SyncError> {
                (**self).resolve_conflict(id, resolution)
            }
            fn peers(&self) -> Result<Vec<SyncPeer>, SyncError> { (**self).peers() }
            fn upsert_peer(&self, peer: &SyncPeer) -> Result<(), SyncError> { (**self).upsert_peer(peer) }
            fn remove_peer(&self, device_id: &str) -> Result<(), SyncError> { (**self).remove_peer(device_id) }
        }
    )*};
}
forward_database!(Box, Rc, Arc);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncIssue {
    pub device_id: Option<String>,
    pub error: SyncError,
}

impl SyncIssue {
    pub fn new(device_id: Option<&str>, error: SyncError) -> Self {
        SyncIssue {
            device_id: device_id.map(str::to_string),
            error,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncRunResult {
    pub pushed_bundles: usize,
    pub pushed_records: usize,
    pub applied: usize,
    pub unchanged: usize,
    pub ignored: usize,
    pub conflicts: Vec<Uuid>,
    pub issues: Vec<SyncIssue>,
    /// A per-run budget was exhausted: run again.
    pub has_more: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncStatus {
    pub last_attempt: Option<DateTime<Utc>>,
    pub last_success: Option<DateTime<Utc>>,
    pub last_error: Option<SyncError>,
    pub pending_conflicts: usize,
}

type Clock = Box<dyn Fn() -> DateTime<Utc> + Send + Sync>;

/// One `sync_once()` = pull every peer's new bundles, then push local changes. Not reentrant (serialised by a lock).
pub struct SyncEngine<D: SyncDatabase> {
    store: D,
    transport: Arc<dyn SyncTransport>,
    keys: Arc<dyn SyncKeyStore>,
    device_name: String,
    limits: SyncLimits,
    now: Clock,
    lock: Mutex<()>,
    status: Mutex<SyncStatus>,
}

impl<D: SyncDatabase> SyncEngine<D> {
    /// `device_name` is shown to the other devices (at most 128 characters are kept).
    pub fn new(
        store: D,
        transport: Arc<dyn SyncTransport>,
        keys: Arc<dyn SyncKeyStore>,
        device_name: &str,
        limits: SyncLimits,
    ) -> Self {
        SyncEngine {
            store,
            transport,
            keys,
            device_name: device_name.graphemes(true).take(128).collect(),
            limits,
            now: Box::new(Utc::now),
            lock: Mutex::new(()),
            status: Mutex::new(SyncStatus::default()),
        }
    }

    /// Replaces the clock (tests).
    pub fn with_clock(mut self, now: impl Fn() -> DateTime<Utc> + Send + Sync + 'static) -> Self {
        self.now = Box::new(now);
        self
    }

    pub fn store(&self) -> &D {
        &self.store
    }

    pub fn transport(&self) -> &Arc<dyn SyncTransport> {
        &self.transport
    }

    pub fn keys(&self) -> &Arc<dyn SyncKeyStore> {
        &self.keys
    }

    pub fn device_name(&self) -> &str {
        &self.device_name
    }

    pub fn limits(&self) -> SyncLimits {
        self.limits
    }

    pub fn status(&self) -> SyncStatus {
        self.status_slot().clone()
    }

    fn status_slot(&self) -> MutexGuard<'_, SyncStatus> {
        self.status.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn run_lock(&self) -> MutexGuard<'_, ()> {
        self.lock.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Fails only when sync can't start (no key, invalid device id, key store or database unavailable). Per-peer and
    /// per-file problems are collected in `issues`; state only advances after a bundle was fully applied.
    pub fn sync_once(&self) -> Result<SyncRunResult, SyncError> {
        let _guard = self.run_lock();
        let mut result = SyncRunResult::default();
        if let Err(e) = self.run(&mut result) {
            let mut status = self.status_slot();
            status.last_attempt = Some((self.now)());
            status.last_error = Some(e.clone());
            return Err(e);
        }
        let conflicts = self.store.conflicts().map(|c| c.len());
        let mut status = self.status_slot();
        status.last_attempt = Some((self.now)());
        status.last_error = result.issues.first().map(|i| i.error.clone());
        if result.issues.is_empty() {
            status.last_success = status.last_attempt;
        }
        if let Ok(n) = conflicts {
            status.pending_conflicts = n;
        }
        Ok(result)
    }

    /// New key epoch, published in the key file when there is one. Returns its recovery code (internal; tests).
    pub fn rotate_key(&self) -> Result<String, SyncError> {
        let _guard = self.run_lock();
        self.rotate_key_locked()
    }

    fn rotate_key_locked(&self) -> Result<String, SyncError> {
        let keyring = self.keys.load()?.ok_or(SyncError::NoKeys)?;
        let rotated = keyring.rotated();
        self.keys.save(&rotated)?;
        // A failed upload isn't an error here: the next run's reconcile_key_file publishes it.
        if let (Some(storage), Some(key)) =
            (self.transport.key_file_storage(), rotated.password_key())
        {
            if let Ok(sealed) = SyncPassword::seal(&rotated.recovery_code(), key) {
                let _ = storage.write_key_file(&sealed);
            }
        }
        Ok(rotated.recovery_code())
    }

    /// Before each run: picks up a key another device replaced (same password), or restores a missing key file.
    /// A key file this device can't open means the password changed elsewhere.
    pub(crate) fn reconcile_key_file(&self) -> Result<(), SyncError> {
        let Some(storage) = self.transport.key_file_storage() else {
            return Ok(());
        };
        let local = self.keys.load()?.ok_or(SyncError::NoKeys)?;
        let stored = storage.read_key_file()?;
        let Some(key) = local.password_key() else {
            if stored.is_some() {
                return Err(SyncError::PasswordRequired); // the group got a password after this device joined
            }
            return Ok(()); // a group from before sync passwords
        };
        let Some(stored) = stored else {
            return storage.write_key_file(&SyncPassword::seal(&local.recovery_code(), key)?);
        };
        let code = SyncPassword::open_with_key(&stored, key)?.ok_or(SyncError::PasswordRequired)?;
        let merged = local.adopting(&code)?; // never downgrades
        if merged != local {
            self.keys.save(&merged)?;
        }
        if merged.recovery_code() != code {
            storage.write_key_file(&SyncPassword::seal(&merged.recovery_code(), key)?)?;
        }
        Ok(())
    }

    /// Device removal = mark the peer removed (its folder is ignored from now on) + rotate, so it can't read new
    /// bundles.
    pub fn remove_device(&self, device_id: &str) -> Result<String, SyncError> {
        let _guard = self.run_lock();
        let existing = self
            .store
            .peers()?
            .into_iter()
            .find(|p| p.device_id == device_id);
        let mut peer =
            existing.unwrap_or_else(|| SyncPeer::new(device_id, device_id, 0, None, true));
        peer.removed = true;
        self.store.upsert_peer(&peer)?;
        self.rotate_key_locked()
    }

    // MARK: Run

    fn run(&self, result: &mut SyncRunResult) -> Result<(), SyncError> {
        self.reconcile_key_file()?;
        let mut keyring = self.keys.load()?.ok_or(SyncError::NoKeys)?;
        let me = self.store.sync_device_id();
        if !is_valid_sync_device_id(&me) {
            return Err(SyncError::InvalidDeviceId(me));
        }
        self.pull(&me, &mut keyring, result)?;
        self.push(&me, &keyring, result)
    }

    fn pull(
        &self,
        me: &str,
        keyring: &mut SyncKeyring,
        result: &mut SyncRunResult,
    ) -> Result<(), SyncError> {
        let mut known: HashMap<String, SyncPeer> = HashMap::new();
        for p in self.store.peers()? {
            known.entry(p.device_id.clone()).or_insert(p);
        }
        let mut budget = self.limits.max_bundles_pulled_per_run;
        let mut devices = match self.transport.device_ids() {
            Ok(d) => d,
            Err(e) => {
                result.issues.push(SyncIssue::new(None, e));
                return Ok(());
            }
        };
        devices.sort();

        for id in devices {
            let known_peer = known.get(&id);
            if id == me || known_peer.is_some_and(|p| p.removed) {
                continue;
            }
            let is_new = known_peer.is_none();
            let mut peer = known_peer
                .cloned()
                .unwrap_or_else(|| SyncPeer::new(id.as_str(), id.as_str(), 0, None, false));
            let mut dirty = is_new;
            match self.read_peer_manifest(&id, is_new, &mut peer, &mut dirty, keyring, result) {
                Ok(true) => {}
                Ok(false) => continue, // adopt a new device only once its authenticated manifest exists
                Err(e) => {
                    result.issues.push(SyncIssue::new(Some(&id), e));
                    if is_new {
                        continue;
                    }
                }
            }
            if dirty {
                self.store.upsert_peer(&peer)?;
            }

            let mut sequences: Vec<i64> = match self.transport.bundle_sequences(&id) {
                Ok(s) => s.into_iter().filter(|&s| s > peer.last_sequence).collect(),
                Err(e) => {
                    result.issues.push(SyncIssue::new(Some(&id), e));
                    continue;
                }
            };
            sequences.sort_unstable();
            for seq in sequences {
                if budget == 0 {
                    result.has_more = true;
                    break;
                }
                budget -= 1;
                let step = match self.transport.read_bundle(&id, seq) {
                    Ok(Some(data)) => self.apply(&data, &mut peer, seq, keyring, result),
                    Ok(None) => break,
                    Err(e) => Err(e),
                };
                if let Err(e) = step {
                    result.issues.push(SyncIssue::new(Some(&id), e));
                    break; // retry this peer from the same point next run
                }
            }
        }
        Ok(())
    }

    /// The manifest part of one peer's pull. Ok(false): no manifest for a device we don't know yet.
    fn read_peer_manifest(
        &self,
        id: &str,
        is_new: bool,
        peer: &mut SyncPeer,
        dirty: &mut bool,
        keyring: &mut SyncKeyring,
        result: &mut SyncRunResult,
    ) -> Result<bool, SyncError> {
        let Some(data) = self.transport.read_manifest(id)? else {
            return Ok(!is_new);
        };
        let (key_id, manifest) = SyncManifest::open(&data, id, keyring, &self.limits)?;
        if key_id == keyring.current_key_id() && keyring.merge_retired(&manifest.retired_keys) {
            self.keys.save(keyring)?;
        }
        // Caught up with a manifest sealed with a newer epoch: everything the peer writes from now on uses it.
        if key_id > peer.key_epoch && manifest.latest_sequence <= peer.last_sequence {
            peer.key_epoch = key_id;
            *dirty = true;
        }
        if manifest.latest_sequence < peer.last_sequence {
            result.issues.push(SyncIssue::new(
                Some(id),
                SyncError::ManifestRollback {
                    device_id: id.to_string(),
                    manifest: manifest.latest_sequence,
                    last_applied: peer.last_sequence,
                },
            ));
        } else if manifest.name != peer.name {
            peer.name = manifest.name.graphemes(true).take(128).collect();
            *dirty = true;
        }
        Ok(true)
    }

    fn apply(
        &self,
        data: &[u8],
        peer: &mut SyncPeer,
        file_sequence: i64,
        keyring: &SyncKeyring,
        result: &mut SyncRunResult,
    ) -> Result<(), SyncError> {
        let (header, records) = SyncBundle::decode(data, keyring, &self.limits)?;
        if header.device_id != peer.device_id {
            return Err(SyncError::DeviceMismatch {
                expected: peer.device_id.clone(),
                found: header.device_id,
            });
        }
        if header.sequence != file_sequence {
            return Err(SyncError::SequenceMismatch {
                expected: file_sequence,
                found: header.sequence,
            });
        }
        if header.sequence <= peer.last_sequence {
            return Err(SyncError::Replay {
                device_id: peer.device_id.clone(),
                sequence: header.sequence,
                last_applied: peer.last_sequence,
            });
        }
        // Overlap (previous < last_sequence) is fine: re-applied records come back `Unchanged`.
        if header.previous > peer.last_sequence {
            return Err(SyncError::Gap {
                device_id: peer.device_id.clone(),
                last_applied: peer.last_sequence,
                bundle_previous: header.previous,
            });
        }
        // Devices never downgrade their key, so a later bundle under an older epoch was forged by a removed device.
        if header.key_id < peer.key_epoch {
            return Err(SyncError::RetiredKey {
                device_id: peer.device_id.clone(),
                key_id: header.key_id,
                peer_epoch: peer.key_epoch,
            });
        }
        let mut synced: Vec<&SyncRecord> = Vec::new();
        // Folders first: a snippet filed in a folder created in the same bundle must find it (else it lands unfiled).
        let (folders, others): (Vec<&SyncRecord>, Vec<&SyncRecord>) = records
            .iter()
            .partition(|r| r.kind == SyncRecordKind::Folder);
        for record in folders.into_iter().chain(others) {
            match self.store.apply_remote(record)? {
                SyncApplyResult::Applied => {
                    result.applied += 1;
                    synced.push(record);
                }
                SyncApplyResult::Unchanged => {
                    result.unchanged += 1;
                    synced.push(record);
                }
                SyncApplyResult::OlderIgnored => result.ignored += 1,
                SyncApplyResult::Conflict(id) => result.conflicts.push(id),
            }
        }
        for record in synced {
            self.store.mark_synced(record)?;
        }
        peer.last_sequence = header.sequence;
        peer.key_epoch = peer.key_epoch.max(header.key_id);
        peer.last_seen = Some((self.now)());
        self.store.upsert_peer(peer)
    }

    fn push(
        &self,
        me: &str,
        keyring: &SyncKeyring,
        result: &mut SyncRunResult,
    ) -> Result<(), SyncError> {
        let mut exported: i64 = 0;
        let mut manifest_current = false;
        let own = self.transport.read_manifest(me).and_then(|data| {
            data.map(|d| SyncManifest::open(&d, me, keyring, &self.limits))
                .transpose()
        });
        match own {
            Ok(Some((key_id, manifest))) => {
                exported = manifest.latest_sequence;
                manifest_current = key_id == keyring.current_key_id()
                    && manifest.name == self.device_name
                    && manifest.retired_keys == keyring.retired_epochs();
            }
            Ok(None) => {}
            // Unreadable own manifest (other group, tampering, wiped folder): re-export everything. Peers skip
            // what they have.
            Err(e) => result.issues.push(SyncIssue::new(Some(me), e)),
        }
        if exported > self.store.latest_local_sequence()? {
            exported = 0; // folder from another database: start over
        }
        // Our newest bundle vanished (provider loss, manual cleanup): peers would wait at a gap forever. Re-export.
        if exported > 0 {
            if let Ok(mine) = self.transport.bundle_sequences(me) {
                if !mine.contains(&exported) {
                    exported = 0;
                }
            }
        }

        let mut limit = self.limits.max_records_per_bundle;
        while result.pushed_bundles < self.limits.max_bundles_pushed_per_run {
            let changes = self.store.local_changes(exported, limit)?;
            let Some(last) = changes.last().map(|c| c.0) else {
                break;
            };
            let records: Vec<SyncRecord> = changes.iter().map(|c| c.1.clone()).collect();
            let data = match SyncBundle::encode(
                &records,
                me,
                last,
                exported,
                (self.now)(),
                keyring,
                &self.limits,
            ) {
                Ok(d) => d,
                Err(SyncError::Oversize) if changes.len() > 1 => {
                    limit = (changes.len() / 2).max(1);
                    continue;
                }
                Err(e) => return Err(e),
            };
            if let Err(e) = self.transport.write_bundle(&data, me, last) {
                result.issues.push(SyncIssue::new(Some(me), e));
                break;
            }
            for record in &records {
                self.store.mark_synced(record)?;
            }
            exported = last;
            result.pushed_bundles += 1;
            result.pushed_records += records.len();
            manifest_current = false;
            limit = self.limits.max_records_per_bundle;
        }
        if result.pushed_bundles == self.limits.max_bundles_pushed_per_run
            && !self.store.local_changes(exported, 1)?.is_empty()
        {
            result.has_more = true;
        }
        if manifest_current {
            return Ok(()); // no write when nothing changed: other devices' watchers stay quiet
        }
        let manifest = SyncManifest {
            device_id: me.to_string(),
            name: self.device_name.clone(),
            latest_sequence: exported,
            retired_keys: keyring.retired_epochs(),
        };
        let written = manifest
            .seal(keyring, (self.now)(), &self.limits)
            .and_then(|sealed| self.transport.write_manifest(&sealed, me));
        if let Err(e) = written {
            result.issues.push(SyncIssue::new(Some(me), e));
        }
        Ok(())
    }
}
