//! Linux-specific behaviour: the change notification over the agent socket, default paths and string semantics.

use super::*;
use std::io::BufRead;
use std::os::unix::net::UnixListener;

#[test]
fn change_notification_sends_one_reload_line_to_the_agent_socket() {
    // Short path: Unix socket paths are limited to ~104 bytes (macOS temp dirs are long).
    let socket = PathBuf::from(format!(
        "/tmp/kl-{}.sock",
        &uuid::Uuid::new_v4().simple().to_string()[..12]
    ));
    let listener = UnixListener::bind(&socket).unwrap();
    let reader = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut line = String::new();
        std::io::BufReader::new(stream)
            .read_line(&mut line)
            .unwrap();
        line
    });
    assert!(ChangeNotification::post_to(&socket));
    let line = reader.join().unwrap();
    let _ = std::fs::remove_file(&socket);
    assert_eq!(line, "{\"type\":\"reload\"}\n");
    let v: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_eq!(v["type"], "reload");
}

#[test]
fn change_notification_without_an_agent_never_fails_or_blocks() {
    let start = std::time::Instant::now();
    assert!(!ChangeNotification::post_to(
        &temp_dir().join("missing.sock")
    ));
    assert!(start.elapsed() <= ChangeNotification::TIMEOUT + std::time::Duration::from_millis(200));
}

#[test]
fn uuids_are_upper_case_and_only_the_hyphenated_form_is_an_id() {
    let id = uuid::Uuid::new_v4();
    let s = uuid_string(&id);
    assert_eq!(s, s.to_uppercase());
    assert_eq!(parse_uuid(&s.to_lowercase()), Some(id));
    assert_eq!(parse_uuid(&id.simple().to_string()), None); // a 32-hex-digit shortcut stays a shortcut
    assert_eq!(parse_uuid(&format!("{{{s}}}")), None);
    let store = open(&temp_db());
    let hex = id.simple().to_string();
    store.insert(&snip(&hex)).unwrap();
    assert_eq!(store.find(&hex).unwrap().unwrap().shortcut, hex);
}

#[test]
fn every_written_file_is_owner_only_and_backups_are_0600() {
    let url = temp_db();
    let store = open(&url);
    store.insert(&snip("/a")).unwrap();
    assert_eq!(mode_of(&url), 0o600);
    assert_eq!(
        mode_of(&DatabaseMaintenanceLock::lock_path_for_database(&url)),
        0o600
    );
    let target = temp_db();
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    store.backup(&target, false, false).unwrap();
    assert_eq!(mode_of(&target), 0o600);
}

#[test]
fn default_path_follows_keyloom_db_or_xdg_paths() {
    // Only reads the environment; never opens anything. With no marker in the real data dir the result is either
    // KEYLOOM_DB or the XDG database path.
    let p = SnippetStore::default_path();
    match std::env::var_os("KEYLOOM_DB").filter(|v| !v.is_empty()) {
        Some(v) if TestIsolation::resolve().ok().flatten().is_none() => {
            assert_eq!(p, PathBuf::from(v))
        }
        _ => assert!(
            p.ends_with("keyloom.db")
                || p.ends_with("keyloom-test-isolation-refused.sqlite3")
                || p.is_absolute()
        ),
    }
}

#[test]
fn payload_round_trip_and_mac_vector() {
    // docs/sync-format.md test vector (SyncFormatVectorTests.contentHashAndJSONEscaping).
    let payload = r#"{"content":"Best wishes,\nAda / Keyloom ✓","createdAt":1767225600000,"enabled":true,"folderID":"11111111-2222-3333-4444-555555555555","id":"AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE","isTemplate":false,"modifiedAt":1767225600000,"name":"Sign-off","revision":2,"shortcut":";sig","trigger":"immediate"}"#;
    let created = chrono::DateTime::from_timestamp(1_767_225_600, 0).unwrap();
    let dev = "0123456789abcdef0123456789abcdef";
    let record = SyncRecord::new(
        SyncRecordKind::Snippet,
        "AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE",
        2,
        created,
        dev,
        false,
        Some(payload.as_bytes().to_vec()),
    );
    assert_eq!(
        SnippetStore::content_hash(&record).unwrap(),
        "310b1676aad6d531d7e846a03f87951534da625c9f129fdb7e4a641dda4fc360"
    );
    let tombstone = SyncRecord::new(SyncRecordKind::Folder, "x", 1, created, "a", true, None);
    assert_eq!(
        SnippetStore::content_hash(&tombstone).unwrap(),
        "e8078f5a6be4c077aa2236c78564ce5882de35fb7db8ac64231dfdd7cd0ec163"
    );
    // Decoding then re-encoding the Mac payload gives the Mac's bytes back (sorted keys, Apple escaping).
    let (s, folder) = payload::decode_snippet(payload.as_bytes()).unwrap();
    assert_eq!(
        String::from_utf8(payload::encode_snippet(&s, folder.as_ref())).unwrap(),
        payload.replace('/', "\\/")
    );
}

#[test]
fn owner_only_reads_are_bounded_and_never_follow_links() {
    let dir = temp_dir();
    let file = dir.join("settings.json");
    assert_eq!(OwnerOnlyFile::read(&file, 10).unwrap(), None);
    OwnerOnlyFile::write(b"0123456789", &file).unwrap();
    assert_eq!(
        OwnerOnlyFile::read(&file, 10).unwrap().as_deref(),
        Some(&b"0123456789"[..])
    );
    let e = OwnerOnlyFile::read(&file, 9).unwrap_err();
    assert_eq!(e.kind(), std::io::ErrorKind::InvalidData);
    // A symlink is refused even when its target is a fine file.
    let link = dir.join("link.json");
    std::os::unix::fs::symlink(&file, &link).unwrap();
    assert!(OwnerOnlyFile::read(&link, 100).is_err());
    // Not a regular file: a directory, and a FIFO (opened without blocking for a writer).
    assert!(OwnerOnlyFile::read(&dir, 100).is_err());
    let fifo = dir.join("fifo");
    rustix::fs::mknodat(
        rustix::fs::CWD,
        &fifo,
        rustix::fs::FileType::Fifo,
        rustix::fs::Mode::from_raw_mode(0o600),
        0,
    )
    .unwrap();
    assert_eq!(
        OwnerOnlyFile::read(&fifo, 100).unwrap_err().kind(),
        std::io::ErrorKind::InvalidData
    );
}

#[test]
fn private_dirs_are_created_0700_with_their_parents() {
    let dir = temp_path("keyloom-tests", "a");
    let deep = dir.join("b/c");
    crate::create_private_dirs(&deep).unwrap();
    crate::create_private_dirs(&deep).unwrap(); // existing: fine
    for d in [&dir, &dir.join("b"), &deep] {
        assert_eq!(mode_of(d), 0o700, "{}", d.display());
    }
}
