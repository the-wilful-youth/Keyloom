//! Ports of DataIntegrityTests.swift and SnippetStoreSyncTests.swift: real SnippetStores (temp databases) +
//! SyncEngine + FolderTransport (temp folder). Every multi-device result here is SIMULATED (one machine, separate
//! databases and folders), not real cross-device validation.

use std::cell::Cell;
use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use chrono::Utc;
use keyloom_core::Snippet;
use keyloom_storage::{SnippetStore, StoreError, StoreOptions, payload};
use uuid::Uuid;

use super::support::*;
use crate::*;

/// One simulated device: its own database in its own temp directory, the shared folder, an in-memory keyring.
struct Mac {
    _dir: tempfile::TempDir,
    store: Rc<SnippetStore>,
    keys: Arc<InMemoryKeyStore>,
    engine: SyncEngine<Box<dyn SyncDatabase>>,
    name: String,
}

impl Mac {
    fn new(name: &str, folder: &Path, code: Option<&str>) -> Mac {
        let dir = make_temp_folder();
        let store = Rc::new(SnippetStore::open(dir.path().join("keyloom.sqlite3")).unwrap());
        let keys = Arc::new(InMemoryKeyStore::new(
            code.map(|c| SyncKeyring::from_recovery_code(c).unwrap()),
        ));
        let engine = Self::engine(
            name,
            Box::new(store.clone()),
            Arc::new(FolderTransport::new(folder)),
            &keys,
        );
        Mac {
            _dir: dir,
            store,
            keys,
            engine,
            name: name.into(),
        }
    }

    fn engine(
        name: &str,
        db: Box<dyn SyncDatabase>,
        transport: Arc<dyn SyncTransport>,
        keys: &Arc<InMemoryKeyStore>,
    ) -> SyncEngine<Box<dyn SyncDatabase>> {
        SyncEngine::new(db, transport, keys.clone(), name, SyncLimits::default())
    }

    fn use_transport(
        &mut self,
        transport: Arc<dyn SyncTransport>,
        db: Option<Box<dyn SyncDatabase>>,
    ) {
        let db = db.unwrap_or_else(|| Box::new(self.store.clone()));
        self.engine = Self::engine(&self.name, db, transport, &self.keys);
    }

    fn id(&self) -> String {
        self.store.sync_device_id().to_string()
    }

    fn snippet(&self, shortcut: &str) -> Option<Snippet> {
        self.store
            .all()
            .unwrap()
            .into_iter()
            .find(|s| s.shortcut == shortcut)
    }

    fn insert(&self, name: &str, shortcut: &str, content: &str, folder: Option<&str>) {
        let mut s = Snippet::new(name, shortcut, content);
        s.folder = folder.map(str::to_string);
        self.store.insert(&s).unwrap();
    }

    fn edit(&self, shortcut: &str, content: &str) {
        let mut s = self.snippet(shortcut).expect("snippet exists");
        s.content = content.into();
        self.store.update(&s).unwrap();
    }

    fn sync(&self) -> SyncRunResult {
        let r = self.engine.sync_once().unwrap();
        assert!(r.issues.is_empty(), "{}: {:?}", self.name, r.issues);
        r
    }

    fn sync_any(&self) -> SyncRunResult {
        self.engine.sync_once().unwrap()
    }

    fn conflicts(&self) -> Vec<SyncConflict> {
        self.store.conflicts().unwrap()
    }

    fn has_keys(&self) -> bool {
        self.keys.load().unwrap().is_some()
    }

    /// Every text this device still holds: live, stored conflict copies (both sides), variables.
    fn all_texts(&self) -> HashSet<String> {
        let mut out: HashSet<String> = self
            .store
            .all()
            .unwrap()
            .into_iter()
            .map(|s| s.content)
            .collect();
        for c in self.conflicts() {
            for r in std::iter::once(&c.remote).chain(c.local.as_ref()) {
                let Some(p) = &r.payload else { continue };
                match r.kind {
                    SyncRecordKind::Snippet => {
                        if let Ok((s, _)) = payload::decode_snippet(p) {
                            out.insert(s.content);
                        }
                    }
                    SyncRecordKind::Variable => {
                        if let Ok((_, value, _)) = payload::decode_variable(p) {
                            out.insert(value);
                        }
                    }
                    SyncRecordKind::Folder => {}
                }
            }
        }
        out.extend(self.store.variables().unwrap().into_values());
        out
    }

    fn live_state(&self) -> Vec<String> {
        let mut lines: Vec<String> = self
            .store
            .all()
            .unwrap()
            .into_iter()
            .map(|s| {
                format!(
                    "{}|{}|{}|{}|{}",
                    s.id,
                    s.shortcut,
                    s.content,
                    s.folder.as_deref().unwrap_or("-"),
                    s.enabled
                )
            })
            .collect();
        lines.sort();
        let mut folders: Vec<String> = self
            .store
            .folders()
            .unwrap()
            .into_iter()
            .map(|f| format!("folder|{}|{}", f.id, f.name))
            .collect();
        folders.sort();
        lines.extend(folders);
        lines.extend(
            self.store
                .variable_entries()
                .unwrap()
                .into_iter()
                .filter(|v| v.synced)
                .map(|v| format!("var|{}|{}", v.name, v.value)),
        );
        lines
    }
}

/// `n` devices paired through one folder, sorted by device id so pull order is known (the engine pulls peers in
/// device-id order).
fn macs(n: usize, folder: &Path) -> Vec<Mac> {
    let code = SyncKeyring::generate().recovery_code();
    let mut m: Vec<Mac> = (0..n)
        .map(|i| Mac::new(&format!("Mac {i}"), folder, Some(&code)))
        .collect();
    m.sort_by_key(|d| d.id());
    m
}

/// Runs every device until a full round changes nothing (bounded).
fn settle(devices: &[&Mac]) {
    for _ in 0..6 {
        let mut quiet = true;
        for d in devices {
            let r = d.sync_any();
            if r.pushed_bundles > 0 || r.applied > 0 || !r.conflicts.is_empty() {
                quiet = false;
            }
        }
        if quiet {
            return;
        }
    }
}

fn settle_all(m: &[Mac]) {
    settle(&m.iter().collect::<Vec<_>>());
}

fn resolve_all(m: &Mac, resolution: SyncConflictResolution) {
    for c in m.conflicts() {
        m.store.resolve_conflict(&c.id, resolution).unwrap();
    }
}

/// Simulates lost peer bookkeeping (upsert_peer never moves backwards by design).
fn reset_peer_sequences(store: &SnippetStore) {
    rusqlite::Connection::open(store.path())
        .unwrap()
        .execute("UPDATE sync_peers SET last_sequence = 0", [])
        .unwrap();
}

fn bundle_names(dir: &Path) -> Vec<i64> {
    let mut v: Vec<i64> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| {
            let n = e.unwrap().file_name().to_string_lossy().into_owned();
            n.strip_suffix(".klsb")?.parse().ok()
        })
        .collect();
    v.sort_unstable();
    v
}

fn files_under(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            files_under(&p, out);
        } else {
            out.push(p);
        }
    }
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

// MARK: 1. offline

#[test]
fn offline_everything_local_works_without_sync_setup() {
    let folder = make_temp_folder();
    let m = Mac::new("Offline", folder.path(), None);
    let f = m.store.create_folder("Work").unwrap();
    m.insert("Sig", ";sig", "Regards", Some("Work"));
    let mut t = Snippet::new("T", ";t", "Hi {var:who} #{counter:n}");
    t.is_template = true;
    m.store.insert(&t).unwrap();
    m.edit(";sig", "Best");
    m.store.rename_folder(&f.id, "Office").unwrap();
    m.store.set_variable("who", Some("Ann")).unwrap();
    m.store.begin_transaction().unwrap();
    m.store.reserve_counter("n").unwrap();
    m.store.commit().unwrap();
    assert!(
        m.store.search("best").unwrap().len() == 1 && m.store.index_entries().unwrap().len() == 2
    );
    let archive = m
        .store
        .export_archive(None, false, &HashSet::from(["who".to_string()]), true)
        .unwrap();
    assert!(archive.snippets.len() == 2 && archive.counters.unwrap()["n"] == 1);
    let backup_dir = make_temp_folder();
    let backup = backup_dir.path().join("b.sqlite3");
    m.store.backup(&backup, false, false).unwrap();
    assert_eq!(SnippetStore::validate_backup(&backup).unwrap().snippets, 2);
    m.store.delete(&m.snippet(";t").unwrap().id).unwrap();
    let contents: Vec<String> = m
        .store
        .all()
        .unwrap()
        .into_iter()
        .map(|s| s.content)
        .collect();
    assert_eq!(contents, ["Best"]);
    // Sync without a key refuses to start and writes nothing anywhere.
    assert_eq!(m.engine.sync_once().unwrap_err(), SyncError::NoKeys);
    assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 0);
    assert_eq!(m.store.all().unwrap()[0].folder.as_deref(), Some("Office"));
}

// MARK: 2. pairing

#[test]
fn pairing_accepts_code_variants_and_rejects_a_wrong_code_without_side_effects() {
    let folder = make_temp_folder();
    let code = SyncKeyring::generate().recovery_code();
    let a = Mac::new("A", folder.path(), Some(&code));
    let b = Mac::new(
        "B",
        folder.path(),
        Some(&code.to_lowercase().replace('-', " ")),
    );
    let c_code = format!(
        "  {}\n",
        code.replace('-', "").replace('0', "o").replace('1', "l")
    );
    let c = Mac::new("C", folder.path(), Some(&c_code));
    assert!(
        b.keys.load().unwrap() == a.keys.load().unwrap()
            && c.keys.load().unwrap() == a.keys.load().unwrap()
    );

    // One wrong character (checksum), truncation and a foreign character are refused before anything is stored.
    let mut chars: Vec<char> = code.chars().collect();
    let i = chars.iter().position(|&ch| ch != '-').unwrap();
    chars[i] = if chars[i] == 'A' { 'B' } else { 'A' };
    let first = &code[..1];
    for bad in [
        chars.iter().collect::<String>(),
        code[..code.len() - 4].to_string(),
        code.replace(first, "U"),
    ] {
        assert!(SyncKeyring::from_recovery_code(&bad).is_err(), "{bad}");
    }
    let d = Mac::new("D", folder.path(), None); // what a failed join leaves: no keyring
    assert!(!d.has_keys());
    assert_eq!(d.engine.sync_once().unwrap_err(), SyncError::NoKeys);

    a.insert("x", ";x", "shared", None);
    let joined: Vec<&Mac> = [&a, &b, &c, &d]
        .into_iter()
        .filter(|m| m.has_keys())
        .collect();
    settle(&joined);
    assert_eq!(b.snippet(";x").unwrap().content, "shared");
    assert_eq!(c.snippet(";x").unwrap().content, "shared");
    assert!(d.store.all().unwrap().is_empty());
    assert!(!device_dir(folder.path(), &d.id()).exists());
}

// MARK: 3. encryption at rest in the folder

#[test]
fn folder_files_hold_no_plaintext_and_tampering_is_detected() {
    let folder = make_temp_folder();
    let code = SyncKeyring::generate().recovery_code();
    let a = Mac::new("DeviceNameMarkerQ7", folder.path(), Some(&code));
    let b = Mac::new("B", folder.path(), Some(&code));
    let markers = [
        "ContentMarkerZ9",
        "NameMarkerK4",
        ";shortcutmarker",
        "DescriptionMarkerW2",
        "FolderMarkerJ5",
        "VariableMarkerX3",
        "DeviceNameMarkerQ7",
        "varmarker",
    ];
    let mut s = Snippet::new(
        "NameMarkerK4",
        ";shortcutmarker",
        format!("ContentMarkerZ9 {}", "pad ".repeat(400)),
    );
    s.description = Some("DescriptionMarkerW2".into());
    s.folder = Some("FolderMarkerJ5".into());
    a.store.insert(&s).unwrap();
    a.store
        .set_variable("varmarker", Some("VariableMarkerX3"))
        .unwrap();
    a.store
        .set_variable_flags("varmarker", true, false)
        .unwrap();
    a.sync();
    b.sync();
    assert_eq!(
        b.store.variables().unwrap()["varmarker"],
        "VariableMarkerX3"
    );

    let mut files = Vec::new();
    files_under(folder.path(), &mut files);
    assert!(files.len() >= 3); // two manifests and A's bundle
    for file in &files {
        let bytes = std::fs::read(file).unwrap();
        for marker in markers {
            let utf16le: Vec<u8> = marker.encode_utf16().flat_map(u16::to_le_bytes).collect();
            let utf16be: Vec<u8> = marker.encode_utf16().flat_map(u16::to_be_bytes).collect();
            for enc in [marker.as_bytes().to_vec(), utf16le, utf16be] {
                assert!(!contains(&bytes, &enc), "{marker} in {}", file.display());
            }
        }
    }

    // Tamper with a new bundle: B reports it, applies nothing, and recovers once the genuine file is back.
    a.edit(";shortcutmarker", "second");
    assert_eq!(a.sync().pushed_bundles, 1);
    let bundles = device_dir(folder.path(), &a.id()).join("bundles");
    let newest = *bundle_names(&bundles).last().unwrap();
    let file = bundles.join(format!("{newest}.klsb"));
    let genuine = std::fs::read(&file).unwrap();
    std::fs::write(&file, flip_byte(&genuine, genuine.len() - 20)).unwrap();
    let bad = b.sync_any();
    assert!(
        bad.issues
            .iter()
            .map(|i| &i.error)
            .eq([&SyncError::AuthenticationFailed])
            && bad.applied == 0
    );
    assert!(
        b.snippet(";shortcutmarker")
            .unwrap()
            .content
            .starts_with("ContentMarkerZ9")
    );
    std::fs::write(&file, &genuine).unwrap();
    assert_eq!(b.sync().applied, 1);
    assert_eq!(b.snippet(";shortcutmarker").unwrap().content, "second");
}

// MARK: 4. concurrent edits across three devices

#[test]
fn unpushed_local_edits_are_never_overwritten_by_a_colliding_revision() {
    // Regression (P0): revision numbers collide across devices. A had two unpushed edits (revision 3) when B's edit
    // built on C's revision 3 arrived; "base_revision == local revision" alone made A apply it and lose its edits.
    let folder = make_temp_folder();
    let m = macs(3, folder.path());
    let (a, b, c) = (&m[0], &m[1], &m[2]);
    c.insert("s", ";s", "base", None);
    settle_all(&m);
    c.edit(";s", "C1");
    c.edit(";s", "C2");
    c.sync(); // C: revision 3
    b.sync();
    b.edit(";s", "B on C2");
    b.sync(); // B: revision 4, base 3 (C's)
    a.edit(";s", "A1");
    a.edit(";s", "A2"); // A: revision 3, never pushed
    a.sync_any(); // pulls B (sorted first) before C, then pushes
    assert!(a.all_texts().contains("A2"));
    settle_all(&m);
    for d in &m {
        assert!(d.all_texts().contains("B on C2"));
    }
    assert!(m.iter().any(|d| d.all_texts().contains("A2")));
    assert!(a.snippet(";s").unwrap().content == "A2" || !a.conflicts().is_empty());
}

#[test]
fn one_versus_three_edits_on_three_devices_keep_every_text_and_converge_after_resolution() {
    for resolution in [
        SyncConflictResolution::KeepLocal,
        SyncConflictResolution::KeepRemote,
        SyncConflictResolution::KeepBoth,
    ] {
        for resolver in 0..3 {
            let folder = make_temp_folder();
            let m = macs(3, folder.path());
            m[0].insert("s", ";s", "base", None);
            settle_all(&m);
            m[0].edit(";s", "A once");
            for i in 1..=3 {
                m[1].edit(";s", &format!("B edit {i}"));
            }
            settle_all(&m);
            for d in &m {
                let t = d.all_texts();
                assert!(
                    t.contains("A once") && t.contains("B edit 3"),
                    "{resolution:?} {resolver} {}",
                    d.name
                );
            }
            // One device resolves; everyone converges on its choice after more rounds.
            resolve_all(&m[resolver], resolution);
            settle_all(&m);
            let expected = m[resolver].live_state();
            for d in &m {
                assert_eq!(
                    d.live_state(),
                    expected,
                    "{resolution:?} resolved on {resolver}: {}",
                    d.name
                );
            }
        }
    }
}

#[test]
fn delete_versus_edit_keeps_the_edit_and_resolves_either_way() {
    for resolution in [
        SyncConflictResolution::KeepLocal,
        SyncConflictResolution::KeepRemote,
    ] {
        let folder = make_temp_folder();
        let m = macs(3, folder.path());
        m[0].insert("s", ";s", "base", None);
        settle_all(&m);
        m[0].store.delete(&m[0].snippet(";s").unwrap().id).unwrap();
        m[1].edit(";s", "edited while deleted elsewhere");
        settle_all(&m);
        for (i, d) in m.iter().enumerate() {
            assert!(
                d.all_texts().contains("edited while deleted elsewhere")
                    || (i == 0 && d.conflicts().len() == 1)
            );
        }
        assert_eq!(
            m[1].snippet(";s").unwrap().content,
            "edited while deleted elsewhere"
        );
        assert_eq!(m[0].conflicts().len(), 1); // the deleting device holds the edit as a conflict
        resolve_all(&m[0], resolution);
        settle_all(&m);
        let expected = m[0].live_state();
        for d in &m {
            assert_eq!(d.live_state(), expected, "{resolution:?} {}", d.name);
        }
        let expected_content = (resolution == SyncConflictResolution::KeepRemote)
            .then(|| "edited while deleted elsewhere".to_string());
        assert_eq!(m[0].snippet(";s").map(|s| s.content), expected_content);
    }
}

#[test]
fn folder_rename_versus_move_and_folder_delete_versus_move_converge() {
    let folder = make_temp_folder();
    let m = macs(3, folder.path());
    let work = m[0].store.create_folder("Work").unwrap();
    m[0].insert("s", ";s", "body", None);
    m[0].insert("t", ";t", "tbody", Some("Work"));
    settle_all(&m);
    m[0].store.rename_folder(&work.id, "Office").unwrap();
    m[1].store
        .move_snippets(&[m[1].snippet(";s").unwrap().id], Some(&work.id))
        .unwrap();
    settle_all(&m);
    for d in &m {
        assert_eq!(
            d.snippet(";s").unwrap().folder.as_deref(),
            Some("Office"),
            "{}",
            d.name
        );
        assert_eq!(
            d.snippet(";t").unwrap().folder.as_deref(),
            Some("Office"),
            "{}",
            d.name
        );
        assert!(d.conflicts().is_empty());
    }
    // Delete the folder on one device while another moves a snippet into it: nothing deleted, all unfiled, no
    // orphan id.
    let other = m[2].store.create_folder("Other").unwrap();
    settle_all(&m);
    m[0].store.delete_folder(&work.id).unwrap();
    m[2].store
        .move_snippets(&[m[2].snippet(";t").unwrap().id], Some(&other.id))
        .unwrap();
    settle_all(&m);
    for d in &m {
        for c in d.conflicts() {
            assert_eq!(c.kind, SyncRecordKind::Snippet);
        }
    }
    resolve_all(&m[1], SyncConflictResolution::KeepRemote); // a bystander resolves
    settle_all(&m);
    let expected = m[1].live_state();
    for d in &m {
        assert_eq!(d.live_state(), expected, "{}", d.name);
        assert_eq!(d.store.all().unwrap().len(), 2);
        let names: Vec<String> = d
            .store
            .folders()
            .unwrap()
            .into_iter()
            .map(|f| f.name)
            .collect();
        assert_eq!(names, ["Other"]);
    }
}

#[test]
fn concurrent_variable_edits_are_preserved_and_converge() {
    let folder = make_temp_folder();
    let m = macs(3, folder.path());
    m[0].store.set_variable("sig", Some("base")).unwrap();
    m[0].store.set_variable_flags("sig", true, false).unwrap();
    settle_all(&m);
    assert!(
        m.iter()
            .all(|d| d.store.variables().unwrap().get("sig").map(String::as_str) == Some("base"))
    );
    m[1].store.set_variable("sig", Some("from 1")).unwrap();
    m[2].store.set_variable("sig", Some("from 2")).unwrap();
    m[2].store
        .set_variable("sig", Some("from 2 again"))
        .unwrap();
    settle_all(&m);
    assert!(m.iter().any(|d| d.all_texts().contains("from 1")));
    assert!(m.iter().any(|d| d.all_texts().contains("from 2 again")));
    resolve_all(&m[1], SyncConflictResolution::KeepRemote);
    settle_all(&m);
    for d in &m {
        resolve_all(d, SyncConflictResolution::KeepLocal);
    }
    settle_all(&m);
    let values: BTreeSet<String> = m
        .iter()
        .map(|d| {
            d.store
                .variables()
                .unwrap()
                .get("sig")
                .cloned()
                .unwrap_or("-".into())
        })
        .collect();
    assert_eq!(values.len(), 1, "{values:?}");

    // A device-local variable with the same name as a synced one is never overwritten silently.
    let folder2 = make_temp_folder();
    let n = macs(2, folder2.path());
    n[1].store.set_variable("home", Some("local only")).unwrap();
    n[0].store.set_variable("home", Some("synced")).unwrap();
    n[0].store.set_variable_flags("home", true, false).unwrap();
    settle_all(&n);
    assert_eq!(n[1].store.variables().unwrap()["home"], "local only");
    assert_eq!(n[1].conflicts().len(), 1);
}

// MARK: 5. duplicates and replays

#[test]
fn redelivered_copied_and_conflicted_copy_bundles_never_duplicate() {
    let folder = make_temp_folder();
    let m = macs(2, folder.path());
    let (a, b) = (&m[0], &m[1]);
    a.insert("one", ";one", "1", None);
    a.sync();
    a.insert("two", ";two", "2", None);
    a.sync();
    let a_bundles = device_dir(folder.path(), &a.id()).join("bundles");
    let seqs = bundle_names(&a_bundles);
    assert_eq!(seqs.len(), 2);
    let first = a_bundles.join(format!("{}.klsb", seqs[0]));
    // Provider conflict copies and hidden temp names next to the real files are ignored.
    for name in [
        format!("{} 2.klsb", seqs[0]),
        format!("{} (conflicted copy 2026-12-06).klsb", seqs[0]),
        format!(".{}.klsb.ABC.tmp", seqs[1]),
        format!("{}.klsb.icloud", seqs[1]),
    ] {
        std::fs::copy(&first, a_bundles.join(name)).unwrap();
    }
    b.sync();
    assert_eq!(b.store.all().unwrap().len(), 2);
    // Re-delivery (peer state lost) and repeated runs: unchanged, no duplicates.
    reset_peer_sequences(&b.store);
    let again = b.sync();
    assert!(again.applied == 0 && again.unchanged == 2 && again.conflicts.is_empty());
    // An old bundle copied under a newer name, or into another device's folder, is rejected; data is untouched.
    std::fs::copy(&first, a_bundles.join("99999.klsb")).unwrap();
    let b_dir = device_dir(folder.path(), &b.id()).join("bundles");
    std::fs::create_dir_all(&b_dir).unwrap();
    std::fs::copy(&first, b_dir.join("77777.klsb")).unwrap();
    let c = Mac::new(
        "C",
        folder.path(),
        Some(&a.keys.load().unwrap().unwrap().recovery_code()),
    );
    let r = c.sync_any();
    assert!(
        r.issues
            .iter()
            .any(|i| matches!(i.error, SyncError::SequenceMismatch { .. }))
    );
    assert!(
        r.issues
            .iter()
            .any(|i| matches!(i.error, SyncError::DeviceMismatch { .. }))
    );
    assert!(c.store.all().unwrap().len() == 2 && b.store.all().unwrap().len() == 2);
}

// MARK: 6. deletion propagation

#[test]
fn tombstones_propagate_and_meet_stale_live_copies_safely() {
    let folder = make_temp_folder();
    let m = macs(3, folder.path());
    let (a, b, c) = (&m[0], &m[1], &m[2]);
    a.insert("gone", ";gone", "delete me", None);
    a.insert("kept", ";kept", "base", None);
    settle_all(&m);
    // C goes offline with an untouched copy of ;gone and an edited copy of ;kept.
    c.edit(";kept", "C offline edit");
    a.store.delete(&a.snippet(";gone").unwrap().id).unwrap();
    a.store.delete(&a.snippet(";kept").unwrap().id).unwrap();
    a.sync();
    b.sync();
    assert!(b.snippet(";gone").is_none() && b.snippet(";kept").is_none());
    settle_all(&m);
    assert!(c.snippet(";gone").is_none()); // untouched stale copy: deletion applies
    assert_eq!(c.snippet(";kept").unwrap().content, "C offline edit"); // edited stale copy: kept, conflict recorded
    assert_eq!(c.conflicts().len(), 1);
    assert!(m.iter().any(|d| d.all_texts().contains("C offline edit")));
    // A re-created snippet with the deleted shortcut doesn't collide with the tombstone.
    b.insert("gone", ";gone", "new life", None);
    settle_all(&m);
    assert!(
        m.iter()
            .all(|d| d.snippet(";gone").map(|s| s.content).as_deref() == Some("new life"))
    );

    // Folder deletion with snippets: snippets survive, unfiled, on every device.
    let f = a.store.create_folder("Doomed").unwrap();
    a.insert("in", ";in", "inside", Some("Doomed"));
    settle_all(&m);
    a.store.delete_folder(&f.id).unwrap();
    settle_all(&m);
    for d in &m {
        let s = d.snippet(";in").unwrap();
        assert!(s.content == "inside" && s.folder.is_none(), "{}", d.name);
        assert!(
            !d.store
                .folders()
                .unwrap()
                .iter()
                .any(|f| f.name == "Doomed")
        );
    }
}

// MARK: 7. interrupted sync

/// Wraps a transport and fails chosen operations a set number of times.
struct FlakyTransport {
    inner: FolderTransport,
    fail_write_bundle: Mutex<u32>,
    fail_write_manifest: Mutex<u32>,
    fail_read_bundle: Mutex<u32>,
}

impl FlakyTransport {
    fn new(folder: &Path) -> Self {
        FlakyTransport {
            inner: FolderTransport::new(folder),
            fail_write_bundle: Mutex::new(0),
            fail_write_manifest: Mutex::new(0),
            fail_read_bundle: Mutex::new(0),
        }
    }

    fn take(counter: &Mutex<u32>) -> bool {
        let mut n = counter.lock().unwrap();
        if *n > 0 {
            *n -= 1;
            return true;
        }
        false
    }
}

impl SyncTransport for FlakyTransport {
    fn device_ids(&self) -> Result<Vec<String>, SyncError> {
        self.inner.device_ids()
    }
    fn read_manifest(&self, device_id: &str) -> Result<Option<Vec<u8>>, SyncError> {
        self.inner.read_manifest(device_id)
    }
    fn write_manifest(&self, data: &[u8], device_id: &str) -> Result<(), SyncError> {
        if Self::take(&self.fail_write_manifest) {
            return Err(SyncError::Transport("simulated crash".into()));
        }
        self.inner.write_manifest(data, device_id)
    }
    fn bundle_sequences(&self, device_id: &str) -> Result<Vec<i64>, SyncError> {
        self.inner.bundle_sequences(device_id)
    }
    fn read_bundle(&self, device_id: &str, sequence: i64) -> Result<Option<Vec<u8>>, SyncError> {
        if Self::take(&self.fail_read_bundle) {
            return Err(SyncError::Transport("simulated read failure".into()));
        }
        self.inner.read_bundle(device_id, sequence)
    }
    fn write_bundle(&self, data: &[u8], device_id: &str, sequence: i64) -> Result<(), SyncError> {
        if Self::take(&self.fail_write_bundle) {
            return Err(SyncError::Transport("simulated crash".into()));
        }
        self.inner.write_bundle(data, device_id, sequence)
    }
    fn start_watching(&self, _: ChangeHandler) -> Result<(), SyncError> {
        Ok(())
    }
    fn stop_watching(&self) {}
}

/// Forwards to a store but "crashes" (fails) at a chosen step, as if the process died there.
struct CrashingDatabase {
    inner: Rc<SnippetStore>,
    crash_on_upsert_peer: Rc<Cell<u32>>,
    crash_on_mark_synced: Rc<Cell<u32>>,
}

fn crash() -> SyncError {
    SyncError::Database("Crash: simulated".into())
}

impl SyncDatabase for CrashingDatabase {
    fn sync_device_id(&self) -> String {
        SyncDatabase::sync_device_id(&*self.inner)
    }
    fn local_changes(&self, after: i64, limit: usize) -> Result<Vec<(i64, SyncRecord)>, SyncError> {
        SyncDatabase::local_changes(&*self.inner, after, limit)
    }
    fn latest_local_sequence(&self) -> Result<i64, SyncError> {
        SyncDatabase::latest_local_sequence(&*self.inner)
    }
    fn apply_remote(&self, record: &SyncRecord) -> Result<SyncApplyResult, SyncError> {
        SyncDatabase::apply_remote(&*self.inner, record)
    }
    fn mark_synced(&self, record: &SyncRecord) -> Result<(), SyncError> {
        if self.crash_on_mark_synced.get() > 0 {
            self.crash_on_mark_synced
                .set(self.crash_on_mark_synced.get() - 1);
            return Err(crash());
        }
        SyncDatabase::mark_synced(&*self.inner, record)
    }
    fn conflicts(&self) -> Result<Vec<SyncConflict>, SyncError> {
        SyncDatabase::conflicts(&*self.inner)
    }
    fn resolve_conflict(
        &self,
        id: &Uuid,
        resolution: SyncConflictResolution,
    ) -> Result<(), SyncError> {
        SyncDatabase::resolve_conflict(&*self.inner, id, resolution)
    }
    fn peers(&self) -> Result<Vec<SyncPeer>, SyncError> {
        SyncDatabase::peers(&*self.inner)
    }
    fn upsert_peer(&self, peer: &SyncPeer) -> Result<(), SyncError> {
        if self.crash_on_upsert_peer.get() > 0 && peer.last_sequence > 0 {
            self.crash_on_upsert_peer
                .set(self.crash_on_upsert_peer.get() - 1);
            return Err(crash());
        }
        SyncDatabase::upsert_peer(&*self.inner, peer)
    }
    fn remove_peer(&self, device_id: &str) -> Result<(), SyncError> {
        SyncDatabase::remove_peer(&*self.inner, device_id)
    }
}

#[test]
fn interrupted_runs_recover_without_duplicates_or_losses() {
    let folder = make_temp_folder();
    let mut m = macs(2, folder.path());
    for i in 0..5 {
        m[0].insert(&format!("n{i}"), &format!(";s{i}"), &format!("v{i}"), None);
    }

    // Push crashes: before the bundle exists, then after the bundle but before the manifest.
    let flaky = Arc::new(FlakyTransport::new(folder.path()));
    m[0].use_transport(flaky.clone(), None);
    *flaky.fail_write_bundle.lock().unwrap() = 1;
    assert_eq!(m[0].sync_any().pushed_bundles, 0);
    *flaky.fail_write_manifest.lock().unwrap() = 1;
    assert_eq!(m[0].sync_any().pushed_bundles, 1);
    assert_eq!(m[0].sync().pushed_bundles, 1); // same range re-exported (manifest missing), file overwritten
    // A leftover temp file from a killed writer is ignored.
    std::fs::write(
        device_dir(folder.path(), &m[0].id()).join("bundles/.5.klsb.DEAD.tmp"),
        "partial",
    )
    .unwrap();

    // Pull crashes between applying records and saving the peer's sequence (and before mark_synced).
    let upsert = Rc::new(Cell::new(0));
    let mark = Rc::new(Cell::new(0));
    let b_store = m[1].store.clone();
    let crashing = || CrashingDatabase {
        inner: b_store.clone(),
        crash_on_upsert_peer: upsert.clone(),
        crash_on_mark_synced: mark.clone(),
    };
    let db: Box<dyn SyncDatabase> = Box::new(crashing());
    let b_folder: Arc<dyn SyncTransport> = Arc::new(FolderTransport::new(folder.path()));
    upsert.set(1);
    m[1].use_transport(b_folder.clone(), Some(db));
    assert_eq!(m[1].sync_any().issues.len(), 1); // reported for that peer; its sequence not saved
    assert_eq!(
        m[1].store
            .peers()
            .unwrap()
            .first()
            .map_or(0, |p| p.last_sequence),
        0
    );
    assert_eq!(m[1].store.all().unwrap().len(), 5);
    mark.set(1);
    let db: Box<dyn SyncDatabase> = Box::new(crashing());
    m[1].use_transport(b_folder, Some(db));
    assert_eq!(m[1].sync_any().issues.len(), 1);
    let rerun = m[1].sync();
    assert!(rerun.conflicts.is_empty() && rerun.applied == 0);
    assert!(m[1].store.all().unwrap().len() == 5 && m[1].conflicts().is_empty());

    // A transient read failure stops that peer for the run only.
    m[0].edit(";s0", "edited");
    m[0].sync();
    let b_flaky = Arc::new(FlakyTransport::new(folder.path()));
    m[1].use_transport(b_flaky.clone(), None);
    *b_flaky.fail_read_bundle.lock().unwrap() = 1;
    assert_eq!(m[1].sync_any().applied, 0);
    assert_eq!(m[1].sync().applied, 1);
    assert_eq!(m[1].snippet(";s0").unwrap().content, "edited");
}

#[test]
fn manifest_written_but_bundle_lost_is_repaired_by_the_author() {
    // Regression (P1): if the author's newest bundle disappears from the folder while its manifest stays, peers
    // waited at a gap forever because the author never re-exported.
    let folder = make_temp_folder();
    let m = macs(2, folder.path());
    let (a, b) = (&m[0], &m[1]);
    a.insert("one", ";one", "1", None);
    a.sync();
    b.sync();
    a.insert("two", ";two", "2", None);
    a.sync();
    let bundles = device_dir(folder.path(), &a.id()).join("bundles");
    let newest = *bundle_names(&bundles).last().unwrap();
    std::fs::remove_file(bundles.join(format!("{newest}.klsb"))).unwrap();
    assert_eq!(b.sync().applied, 0);
    a.sync_any();
    b.sync();
    assert_eq!(b.snippet(";two").unwrap().content, "2");
    assert_eq!(b.store.all().unwrap().len(), 2);
}

// MARK: 11. counters never travel

#[test]
fn counters_never_leave_the_device() {
    let folder = make_temp_folder();
    let m = macs(2, folder.path());
    let mut inv = Snippet::new("inv", ";inv", "#{counter:invoice}");
    inv.is_template = true;
    m[0].store.insert(&inv).unwrap();
    m[0].store.set_counter("invoice", Some(41)).unwrap();
    m[0].store.begin_transaction().unwrap();
    m[0].store.reserve_counter("invoice").unwrap();
    m[0].store.commit().unwrap();
    settle_all(&m);
    assert_eq!(m[1].store.counter_value("invoice").unwrap(), 0);
    assert_eq!(m[0].store.counter_value("invoice").unwrap(), 42);
    let keyring = m[0].keys.load().unwrap().unwrap();
    let dir = device_dir(folder.path(), &m[0].id()).join("bundles");
    for e in std::fs::read_dir(&dir).unwrap() {
        let data = std::fs::read(e.unwrap().path()).unwrap();
        let (_, records) = SyncBundle::decode(&data, &keyring, &SyncLimits::default()).unwrap();
        assert!(!records.is_empty());
        for r in records {
            let json =
                String::from_utf8_lossy(r.payload.as_deref().unwrap_or_default()).into_owned();
            assert!(!json.contains("\"value\":42") && !json.contains("\"value\":41"));
        }
    }
}

// MARK: 12. parallel writers including sync applies

#[test]
fn parallel_writers_and_sync_applies_keep_the_database_consistent() {
    let dir = make_temp_folder();
    let url = dir.path().join("keyloom.sqlite3");
    let setup = SnippetStore::open(&url).unwrap();
    setup
        .insert(&Snippet::new("shared", ";shared", "0"))
        .unwrap();
    let shared_id = setup.find(";shared").unwrap().unwrap().id;
    drop(setup);
    let remote_records: Vec<SyncRecord> = (0..40)
        .map(|i| {
            let s = Snippet::new(format!("p{i}"), format!(";p{i}z"), format!("remote {i}"));
            SyncRecord::new(
                SyncRecordKind::Snippet,
                s.id.hyphenated().to_string().to_uppercase(),
                1,
                Utc::now(),
                "peerdevice",
                false,
                Some(payload::encode_snippet(&s, None)),
            )
        })
        .collect();
    let updates = Mutex::new(0);
    let conflicts = Mutex::new(0);
    let failures = Mutex::new(Vec::<String>::new());
    std::thread::scope(|scope| {
        for worker in 0..8 {
            let (url, remote_records) = (&url, &remote_records);
            let (updates, conflicts, failures) = (&updates, &conflicts, &failures);
            scope.spawn(move || {
                let run = || -> Result<(), StoreError> {
                    let store = SnippetStore::open_with(
                        url,
                        StoreOptions {
                            check_integrity: false,
                            ..StoreOptions::default()
                        },
                    )?;
                    for i in 0..25 {
                        match worker % 4 {
                            0 => {
                                store.insert(&Snippet::new("w", format!(";w{worker}-{i}z"), "x"))?
                            }
                            1 => {
                                store.create_folder(&format!("F{worker}-{i}"))?;
                            }
                            2 => store.set_variable(
                                &format!("v{worker}x{}", i % 5),
                                Some(&i.to_string()),
                            )?,
                            _ => {
                                for r in remote_records
                                    .iter()
                                    .filter(|r| usize::from(r.id.as_bytes()[0]) % 4 == i % 4)
                                {
                                    store.apply_remote(r)?;
                                }
                            }
                        }
                        // Everyone also races on one snippet with optimistic concurrency.
                        let mut s = store.find(";shared")?.expect("shared");
                        s.content = format!("{worker}-{i}");
                        match store.update(&s) {
                            Ok(_) => *updates.lock().unwrap() += 1,
                            Err(StoreError::Conflict(_)) => *conflicts.lock().unwrap() += 1,
                            Err(e) => return Err(e),
                        }
                    }
                    Ok(())
                };
                if let Err(e) = run() {
                    failures.lock().unwrap().push(format!("{worker}: {e}"));
                }
            });
        }
    });
    let failures = failures.into_inner().unwrap();
    assert!(failures.is_empty(), "{failures:?}");
    let (updates, conflicts) = (
        updates.into_inner().unwrap(),
        conflicts.into_inner().unwrap(),
    );
    let ok: String = rusqlite::Connection::open(&url)
        .unwrap()
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .unwrap();
    assert_eq!(ok, "ok");
    let store = SnippetStore::open(&url).unwrap();
    assert_eq!(
        store
            .find(&shared_id.to_string())
            .unwrap()
            .unwrap()
            .revision,
        1 + updates as i64
    ); // every successful update counted once
    assert!(updates + conflicts == 200 && updates > 0);
    assert_eq!(store.all().unwrap().len(), 1 + 2 * 25 + 40);
    assert_eq!(store.folders().unwrap().len(), 2 * 25);
    assert_eq!(store.variables().unwrap().len(), 2 * 5);
}

// MARK: known limitation (P2)

#[test]
fn same_named_folders_created_before_pairing_lose_no_snippets() {
    // Two libraries that each had a "Work" folder (different ids) before pairing: the second folder is held as a
    // conflict and its snippets arrive unfiled on the other device. Current behaviour, not silent loss.
    let folder = make_temp_folder();
    let m = macs(2, folder.path());
    m[0].insert("a", ";a", "from 0", Some("Work"));
    m[1].insert("b", ";b", "from 1", Some("Work"));
    settle_all(&m);
    for d in &m {
        let contents: BTreeSet<String> = d
            .store
            .all()
            .unwrap()
            .into_iter()
            .map(|s| s.content)
            .collect();
        assert_eq!(
            contents,
            BTreeSet::from(["from 0".to_string(), "from 1".to_string()])
        );
        let names: Vec<String> = d
            .store
            .folders()
            .unwrap()
            .into_iter()
            .map(|f| f.name)
            .collect();
        assert_eq!(names, ["Work"]);
        let kinds: Vec<SyncRecordKind> = d.conflicts().into_iter().map(|c| c.kind).collect();
        assert_eq!(kinds, [SyncRecordKind::Folder]);
    }
}

/// The journal sends each record at its last change, so a folder renamed after a snippet was filed in it comes after
/// the snippet in the first bundle. The receiver applies folders first, or the snippet lands unfiled.
#[test]
fn snippet_filed_in_a_folder_renamed_before_the_first_sync_keeps_its_folder() {
    let folder = make_temp_folder();
    let m = macs(2, folder.path());
    let work = m[0].store.create_folder("Work").unwrap();
    m[0].insert("t", ";t", "body", Some("Work"));
    m[0].store.rename_folder(&work.id, "Office").unwrap();
    m[0].sync();
    m[1].sync();
    assert_eq!(
        m[1].snippet(";t").unwrap().folder.as_deref(),
        Some("Office")
    );
}

// MARK: SnippetStoreSyncTests.swift

fn pair_real(folder: &Path) -> (Mac, Mac) {
    let code = SyncKeyring::generate().recovery_code();
    (
        Mac::new("Mac A", folder, Some(&code)),
        Mac::new("Mac B", folder, Some(&code)),
    )
}

#[test]
fn snippet_stores_sync_create_edit_delete() {
    let folder = make_temp_folder();
    let (a, b) = pair_real(folder.path());
    a.insert("Hello", ";hi", "Hello there", Some("Greetings"));
    a.sync();
    b.sync();
    let received = b.snippet(";hi").unwrap();
    assert!(received.content == "Hello there" && received.folder.as_deref() == Some("Greetings"));
    assert_eq!(b.engine.store().peers().unwrap()[0].name, "Mac A");

    b.edit(";hi", "Hi!");
    b.sync();
    a.sync();
    assert_eq!(a.snippet(";hi").unwrap().content, "Hi!");

    a.store.delete(&received.id).unwrap();
    a.sync();
    b.sync();
    assert!(b.snippet(";hi").is_none());
    assert!(a.conflicts().is_empty() && b.conflicts().is_empty());
    assert!(a.sync().pushed_bundles == 0 && b.sync().applied == 0); // idempotent
}

#[test]
fn snippet_stores_preserve_concurrent_edits() {
    let folder = make_temp_folder();
    let (a, b) = pair_real(folder.path());
    a.insert("Sig", ";sig", "base", None);
    a.sync();
    b.sync();
    // Same number of edits on both sides.
    a.edit(";sig", "from A");
    b.edit(";sig", "from B");
    a.sync();
    assert_eq!(b.sync().conflicts.len(), 1);
    assert_eq!(a.sync().conflicts.len(), 1);
    assert!(
        a.snippet(";sig").unwrap().content == "from A"
            && b.snippet(";sig").unwrap().content == "from B"
    );
}

#[test]
fn snippet_stores_more_edits_elsewhere_do_not_lose_data() {
    let folder = make_temp_folder();
    let (a, b) = pair_real(folder.path());
    a.insert("Sig", ";sig", "base", None);
    a.sync();
    b.sync();
    a.edit(";sig", "A once");
    for i in 1..=3 {
        b.edit(";sig", &format!("B edit {i}"));
    }
    a.sync();
    assert_eq!(b.sync().conflicts.len(), 1); // B keeps its own and stores A's edit: nothing silently lost
    assert_eq!(b.snippet(";sig").unwrap().content, "B edit 3");
    assert_eq!(a.sync().conflicts.len(), 1); // A keeps its own and stores B's
    assert_eq!(a.snippet(";sig").unwrap().content, "A once");
    assert_eq!(a.conflicts()[0].remote.revision, 4);
}
