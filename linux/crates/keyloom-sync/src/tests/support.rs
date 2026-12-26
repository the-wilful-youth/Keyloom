//! Port of SyncTestSupport.swift (the parts that don't need the engine).

use std::path::{Path, PathBuf};

pub fn make_temp_folder() -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix("keyloom-sync-tests-")
        .tempdir()
        .expect("temp dir")
}

pub fn device_dir(folder: &Path, id: &str) -> PathBuf {
    folder.join(format!("keyloom-sync/v1/devices/{id}"))
}

pub fn flip_byte(data: &[u8], index: usize) -> Vec<u8> {
    let mut d = data.to_vec();
    d[index] ^= 0x01;
    d
}

pub fn hex(d: &[u8]) -> String {
    d.iter().map(|b| format!("{b:02x}")).collect()
}

// MARK: engine support (the rest of SyncTestSupport.swift)

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use chrono::Utc;
use uuid::Uuid;

use crate::*;

#[derive(Default)]
struct FakeState {
    records: HashMap<String, SyncRecord>,
    synced: HashMap<String, i64>,
    journal: Vec<(i64, String)>,
    seq: i64,
    conflict_rows: Vec<SyncConflict>,
    peer_rows: HashMap<String, SyncPeer>,
}

/// In-memory stand-in for SnippetStore's sync APIs: journal of local edits (remote applies aren't journaled),
/// last-writer-wins by revision, conflict when both sides changed since the last sync.
pub struct FakeDatabase {
    device_id: String,
    state: RefCell<FakeState>,
}

fn key(kind: SyncRecordKind, id: &str) -> String {
    format!("{}/{id}", kind.as_str())
}

impl FakeDatabase {
    pub fn new(device_id: &str) -> Self {
        FakeDatabase {
            device_id: device_id.into(),
            state: RefCell::new(FakeState::default()),
        }
    }

    fn put(&self, kind: SyncRecordKind, id: &str, payload: Option<Vec<u8>>) {
        let k = key(kind, id);
        let mut s = self.state.borrow_mut();
        let revision = s.records.get(&k).map_or(0, |r| r.revision) + 1;
        let deleted = payload.is_none();
        let r = SyncRecord::new(
            kind,
            id,
            revision,
            Utc::now(),
            self.device_id.as_str(),
            deleted,
            payload,
        );
        s.records.insert(k.clone(), r);
        s.seq += 1;
        let seq = s.seq;
        s.journal.push((seq, k));
    }

    pub fn edit(&self, id: &str, text: &str) {
        self.edit_kind(id, text, SyncRecordKind::Snippet);
    }

    pub fn edit_kind(&self, id: &str, text: &str, kind: SyncRecordKind) {
        self.put(kind, id, Some(text.as_bytes().to_vec()));
    }

    pub fn delete(&self, id: &str) {
        self.put(SyncRecordKind::Snippet, id, None);
    }

    pub fn text(&self, id: &str) -> Option<String> {
        self.text_kind(id, SyncRecordKind::Snippet)
    }

    pub fn text_kind(&self, id: &str, kind: SyncRecordKind) -> Option<String> {
        let s = self.state.borrow();
        let r = s.records.get(&key(kind, id))?;
        if r.deleted {
            return None;
        }
        r.payload
            .as_ref()
            .map(|p| String::from_utf8_lossy(p).into_owned())
    }

    pub fn record(&self, k: &str) -> Option<SyncRecord> {
        self.state.borrow().records.get(k).cloned()
    }

    fn conflict(s: &mut FakeState, l: &SyncRecord, r: &SyncRecord) -> SyncApplyResult {
        if let Some(existing) = s.conflict_rows.iter().find(|c| &c.remote == r) {
            return SyncApplyResult::Conflict(existing.id);
        }
        let c = SyncConflict {
            id: Uuid::new_v4(),
            kind: r.kind,
            record_id: r.id.clone(),
            local: Some(l.clone()),
            remote: r.clone(),
            detected_at: Utc::now(),
        };
        let id = c.id;
        s.conflict_rows.push(c);
        SyncApplyResult::Conflict(id)
    }
}

impl SyncDatabase for FakeDatabase {
    fn sync_device_id(&self) -> String {
        self.device_id.clone()
    }

    fn local_changes(&self, after: i64, limit: usize) -> Result<Vec<(i64, SyncRecord)>, SyncError> {
        // Latest entry per record, like SnippetStore (GROUP BY record, MAX(seq)).
        let s = self.state.borrow();
        let mut latest: HashMap<&str, i64> = HashMap::new();
        for (seq, k) in s.journal.iter().filter(|e| e.0 > after) {
            latest.insert(k, *seq);
        }
        let mut entries: Vec<(i64, &str)> = latest.into_iter().map(|(k, q)| (q, k)).collect();
        entries.sort();
        Ok(entries
            .into_iter()
            .take(limit)
            .map(|(seq, k)| {
                let mut r = s.records[k].clone();
                r.base_revision = s.synced.get(k).copied();
                (seq, r)
            })
            .collect())
    }

    fn latest_local_sequence(&self) -> Result<i64, SyncError> {
        Ok(self.state.borrow().seq)
    }

    /// Mirrors keyloom-storage's sync rules (L = local revision, S = synced revision): a newer remote applies only
    /// when its author saw our version or a later one (base >= L when unchanged, == L when changed), else conflict.
    fn apply_remote(&self, r: &SyncRecord) -> Result<SyncApplyResult, SyncError> {
        let k = key(r.kind, &r.id);
        let mut s = self.state.borrow_mut();
        let Some(l) = s.records.get(&k).cloned() else {
            s.records.insert(k.clone(), r.clone());
            s.synced.insert(k, r.revision);
            return Ok(SyncApplyResult::Applied);
        };
        if l.deleted == r.deleted && l.payload == r.payload {
            if r.revision > l.revision {
                s.records.get_mut(&k).expect("present").revision = r.revision;
            }
            s.synced.insert(k, l.revision.max(r.revision));
            return Ok(SyncApplyResult::Unchanged);
        }
        let synced = s.synced.get(&k).copied();
        if synced == Some(l.revision) {
            if r.revision < l.revision {
                return Ok(SyncApplyResult::OlderIgnored);
            }
            if r.revision == l.revision {
                return Ok(Self::conflict(&mut s, &l, r));
            }
            if !r.base_revision.is_some_and(|b| b >= l.revision) {
                return Ok(Self::conflict(&mut s, &l, r));
            }
        } else if !(r.base_revision == Some(l.revision) && r.revision > l.revision) {
            if synced.is_some_and(|sv| r.revision <= sv) {
                return Ok(SyncApplyResult::OlderIgnored);
            }
            return Ok(Self::conflict(&mut s, &l, r));
        }
        s.records.insert(k.clone(), r.clone());
        s.synced.insert(k, r.revision);
        Ok(SyncApplyResult::Applied)
    }

    fn mark_synced(&self, r: &SyncRecord) -> Result<(), SyncError> {
        let mut s = self.state.borrow_mut();
        let e = s.synced.entry(key(r.kind, &r.id)).or_insert(0);
        *e = (*e).max(r.revision);
        Ok(())
    }

    fn conflicts(&self) -> Result<Vec<SyncConflict>, SyncError> {
        Ok(self.state.borrow().conflict_rows.clone())
    }

    fn resolve_conflict(&self, id: &Uuid, _: SyncConflictResolution) -> Result<(), SyncError> {
        self.state
            .borrow_mut()
            .conflict_rows
            .retain(|c| &c.id != id);
        Ok(())
    }

    fn peers(&self) -> Result<Vec<SyncPeer>, SyncError> {
        Ok(self.state.borrow().peer_rows.values().cloned().collect())
    }

    fn upsert_peer(&self, peer: &SyncPeer) -> Result<(), SyncError> {
        self.state
            .borrow_mut()
            .peer_rows
            .insert(peer.device_id.clone(), peer.clone());
        Ok(())
    }

    fn remove_peer(&self, device_id: &str) -> Result<(), SyncError> {
        self.state.borrow_mut().peer_rows.remove(device_id);
        Ok(())
    }
}

pub struct Device {
    pub db: Rc<FakeDatabase>,
    pub keys: Arc<InMemoryKeyStore>,
    pub transport: Arc<FolderTransport>,
    pub engine: SyncEngine<Rc<FakeDatabase>>,
}

impl Device {
    pub fn new(id: &str, folder: &Path, keyring: SyncKeyring) -> Self {
        Self::with_limits(id, folder, keyring, SyncLimits::default())
    }

    pub fn with_limits(id: &str, folder: &Path, keyring: SyncKeyring, limits: SyncLimits) -> Self {
        let db = Rc::new(FakeDatabase::new(id));
        let keys = Arc::new(InMemoryKeyStore::new(Some(keyring)));
        let transport = Arc::new(FolderTransport::new(folder));
        let engine = SyncEngine::new(
            db.clone(),
            transport.clone(),
            keys.clone(),
            &format!("Mac {id}"),
            limits,
        );
        Device {
            db,
            keys,
            transport,
            engine,
        }
    }

    pub fn peer(&self, id: &str) -> Option<SyncPeer> {
        self.db
            .peers()
            .unwrap()
            .into_iter()
            .find(|p| p.device_id == id)
    }

    pub fn sync(&self) -> SyncRunResult {
        self.engine.sync_once().unwrap()
    }

    pub fn keyring(&self) -> SyncKeyring {
        self.keys.load().unwrap().unwrap()
    }
}

/// Every device joins the same freshly generated group through its recovery code.
pub fn pair(ids: &[&str], folder: &Path) -> Vec<Device> {
    pair_with_limits(ids, folder, SyncLimits::default())
}

pub fn pair_with_limits(ids: &[&str], folder: &Path, limits: SyncLimits) -> Vec<Device> {
    let code = SyncKeyring::generate().recovery_code();
    ids.iter()
        .map(|id| {
            Device::with_limits(
                id,
                folder,
                SyncKeyring::from_recovery_code(&code).unwrap(),
                limits,
            )
        })
        .collect()
}

/// Runs every device in order, `rounds` times.
pub fn sync_all(devices: &[&Device], rounds: usize) -> Vec<SyncRunResult> {
    let mut out = Vec::new();
    for _ in 0..rounds {
        for d in devices {
            out.push(d.sync());
        }
    }
    out
}
