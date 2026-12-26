//! Port of SyncPasswordTests.swift (all but `runsKeepTheKeyFileInStepAndAskOnceAfterAPasswordChange`, which drives
//! the engine and lives in tests/engine.rs), plus the change/unlock operations without an engine.

use super::support::{device_dir, make_temp_folder};
use crate::*;

const PASSWORD: &str = "correct horse battery";
/// Tests don't need production rounds.
const FAST: u32 = 100_000;

#[test]
fn key_file_starts_a_group_joins_with_the_password_and_rejects_bad_input() {
    let folder = make_temp_folder();
    let storage = FolderTransport::new(folder.path());
    assert_eq!(
        SyncPassword::connect(&storage, None, "short", FAST).unwrap_err(),
        SyncError::PasswordTooShort(SyncPassword::MINIMUM_LENGTH)
    );
    assert_eq!(storage.read_key_file().unwrap(), None); // nothing written for a rejected password

    let (a, joined_a) = SyncPassword::connect(&storage, None, PASSWORD, FAST).unwrap();
    assert!(!joined_a && a.has_password());
    let file = storage.read_key_file().unwrap().unwrap();
    let text = String::from_utf8(file.clone()).unwrap();
    assert!(!text.contains(PASSWORD) && !text.contains(&a.recovery_code()));
    assert!(text.contains(&format!("\"iterations\":{FAST}")));

    assert_eq!(
        SyncPassword::connect(&storage, None, "not the password", FAST).unwrap_err(),
        SyncError::WrongPassword
    );
    // A leftover key from another group doesn't block joining.
    let (b, joined_b) = SyncPassword::connect(
        &storage,
        Some(&SyncKeyring::generate()),
        PASSWORD,
        SyncPassword::DEFAULT_ITERATIONS,
    )
    .unwrap();
    assert!(joined_b && b.recovery_code() == a.recovery_code() && b.has_password());

    // Hostile file: a round count outside the bounds is refused before any work.
    let mut json: serde_json::Value = serde_json::from_slice(&file).unwrap();
    json["iterations"] = 1.into();
    storage
        .write_key_file(&serde_json::to_vec(&json).unwrap())
        .unwrap();
    assert_eq!(
        SyncPassword::connect(&storage, None, PASSWORD, FAST).unwrap_err(),
        SyncError::Malformed("sync key file".into())
    );
}

#[test]
fn a_group_from_before_passwords_is_not_split() {
    let folder = make_temp_folder();
    std::fs::create_dir_all(device_dir(folder.path(), "old")).unwrap();
    assert_eq!(
        SyncPassword::connect(&FolderTransport::new(folder.path()), None, PASSWORD, FAST)
            .unwrap_err(),
        SyncError::PasswordNotSet
    );
}

#[test]
fn passwords_normalize_unicode() {
    let salt = [7u8; 16];
    let composed = SyncPassword::derive("caf\u{E9} au lait!", &salt, FAST);
    let decomposed = SyncPassword::derive("cafe\u{301} au lait!", &salt, FAST);
    assert_eq!(composed, decomposed);
}

#[test]
fn length_counts_characters_not_bytes() {
    // Ten grapheme clusters, more bytes and scalars: accepted, as Swift's `count`.
    assert!(
        SyncPassword::validate(
            "e\u{301}e\u{301}e\u{301}e\u{301}e\u{301}e\u{301}e\u{301}e\u{301}e\u{301}e\u{301}"
        )
        .is_ok()
    );
    assert!(SyncPassword::validate("éééééééé").is_err());
}

#[test]
fn hostile_key_files_are_refused_before_deriving() {
    let key = SyncPassword::derive(PASSWORD, &[1u8; 16], FAST);
    let good: serde_json::Value =
        serde_json::from_slice(&SyncPassword::seal("code", &key).unwrap()).unwrap();
    let malformed = SyncError::Malformed("sync key file".into());
    let cases: Vec<(&str, serde_json::Value, SyncError)> = vec![
        ("version", 2.into(), SyncError::UnsupportedVersion(2)),
        ("version", 1000.into(), SyncError::UnsupportedVersion(255)),
        ("kdf", "scrypt".into(), malformed.clone()),
        ("iterations", 10_000_001.into(), malformed.clone()),
        ("salt", "AAAA".into(), malformed.clone()),
        ("sealed", "AAAA".into(), malformed.clone()),
        ("salt", "not base64!".into(), malformed.clone()),
    ];
    for (field, value, expected) in cases {
        let mut f = good.clone();
        f[field] = value;
        let data = serde_json::to_vec(&f).unwrap();
        assert_eq!(
            SyncPassword::open_with_password(&data, PASSWORD).unwrap_err(),
            expected,
            "{field}"
        );
    }
    let oversized = format!(
        "{}{}",
        serde_json::to_string(&good).unwrap(),
        " ".repeat(4096)
    );
    assert_eq!(
        SyncPassword::open_with_password(oversized.as_bytes(), PASSWORD).unwrap_err(),
        malformed
    );
    // Kept key: opens only with the same salt.
    let data = serde_json::to_vec(&good).unwrap();
    assert_eq!(
        SyncPassword::open_with_key(&data, &key).unwrap().as_deref(),
        Some("code")
    );
    let other = SyncPassword::derive(PASSWORD, &[2u8; 16], FAST);
    assert_eq!(SyncPassword::open_with_key(&data, &other).unwrap(), None);
}

#[test]
fn change_replaces_key_and_password_and_unlock_joins_again() {
    let folder = make_temp_folder();
    let storage = FolderTransport::new(folder.path());
    let (a, _) = SyncPassword::connect(&storage, None, PASSWORD, FAST).unwrap();
    let (b, _) = SyncPassword::connect(&storage, None, PASSWORD, FAST).unwrap();
    assert_eq!(
        SyncPassword::change(&storage, &a, "short", FAST).unwrap_err(),
        SyncError::PasswordTooShort(10)
    );
    let changed = SyncPassword::change(&storage, &a, "a brand new password", FAST).unwrap();
    assert!(changed.current_key_id() == 2 && changed.key_ids() == vec![1, 2]);
    assert_ne!(
        changed.password_key().unwrap().salt,
        a.password_key().unwrap().salt
    );

    // B's kept key no longer opens the file: it must ask once.
    let file = storage.read_key_file().unwrap().unwrap();
    assert_eq!(
        SyncPassword::open_with_key(&file, b.password_key().unwrap()).unwrap(),
        None
    );
    assert_eq!(
        SyncPassword::unlock(&storage, Some(&b), PASSWORD).unwrap_err(),
        SyncError::WrongPassword
    );
    let unlocked = SyncPassword::unlock(&storage, Some(&b), "a brand new password").unwrap();
    assert_eq!(unlocked.key_ids(), vec![1, 2]); // keeps epoch 1 for older bundles
    assert_eq!(unlocked.recovery_code(), changed.recovery_code());

    let empty = FolderTransport::new(make_temp_folder().path());
    assert_eq!(
        SyncPassword::unlock(&empty, None, PASSWORD).unwrap_err(),
        SyncError::PasswordNotSet
    );
}
