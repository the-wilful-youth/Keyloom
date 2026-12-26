//! Port of SyncFormatVectorTests.swift: fixed vectors for docs/sync-format.md, so this implementation matches the
//! Mac byte for byte. If one of these fails, the on-disk format changed.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use chrono::{DateTime, Utc};

use super::support::{flip_byte, hex};
use crate::*;

const CODE: &str =
    "0400-0001-000G-40R4-0M30-E209-185G-R38E-1W81-24GK-2GAH-C5RR-34D1-P70X-3RFX-2C76";
const DEVICE_ID: &str = "0123456789abcdef0123456789abcdef";
const SNIPPET_PAYLOAD: &str = r#"{"content":"Best wishes,\nAda / Keyloom ✓","createdAt":1767225600000,"enabled":true,"folderID":"11111111-2222-3333-4444-555555555555","id":"AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE","isTemplate":false,"modifiedAt":1767225600000,"name":"Sign-off","revision":2,"shortcut":";sig","trigger":"immediate"}"#;
/// A bundle (sequence 7, previous 3) holding one snippet record; LZFSE-compressed (flags = 1).
const BUNDLE: &str = "S0xTQgEBASAAAAABAAAAAAAAAAcAAAAAAAAAAwAAAZt22qgAMDEyMzQ1Njc4OWFiY2RlZjAxMjM0NTY3ODlhYmNkZWY6Poh+rOAjdY8euqk522+P5CeZneMUdVPe0SURVIs5ueLqRkzbEU6lDymfyGu7W09ttbdrgJgl78gwkzckicb/gcibyC5c6i+mP+hBZOiCOb0T7/aGHh8bRAxCZ0kfkexEXDogu1GbiuaQMzKysAyASk7fyzWXo1m/vChY87rECppkZIzZnNgtkgHFD1Jmsr45gJZCaWzHo5CEQw7O4wUwfEe6GiOXRQvhkHBGFjQLThEs2Q+vmOr0plSYd+WfQSdmHWik0fvP0t/B/Sc/eouIwlsfvz/JJ2wimZn1ZAOdlyjOsWtDlLwhrpxXgQkRGFe5KKUQ8sSDeQEyb3aOA2CJCmVSpkZ8MLRwQX26xxJB/7DtAO5I7JFmQxD10m8QEMkB0NiblfgCJdeT/d/QNxkMvX6L0XjlqdqUaYk+AyY1HFQRTmnUBS7B9vlNvrcNgzJxZlogtmplnt/E38IFHiUpCoL8jWmfdQNzo8uRg0DNTneTz+IrvHQCWOCZpiYFemQxOEQSZxkX4XTsMiAF6edFASwzzvDlV3SFyQJFkt0uk2G6N6Zic8peuwfQmzEo7Mei58MqUhKdp3Ffmg6PXV70iT3qA74nywnW+7q538bV0LCUk1Yrenb35CKDwJuToQ2Ip22EXPBdAerAOsbJDpLcDC1ZeOrbypjgnJTfMkxzSPxpWQ7Nc9cVpHTO+D2j8o+riBKhICKLgvelDFNCRQ0OaTD5tJFSfB7nKZX+jP23x43KU3PqIw==";
/// A manifest (latestSequence 8, name "Example Mac"); uncompressed (flags = 0).
const MANIFEST: &str = "S0xTQgECACAAAAABAAAAAAAAAAgAAAAAAAAAAAAAAZt22qgAMDEyMzQ1Njc4OWFiY2RlZjAxMjM0NTY3ODlhYmNkZWYgzrjiqIdVeNQ5IVxTqeARyArxg+u8NLaG9BEDVV/9Vl7H5UNTZubDvc4gBxAOOnoycWs+qatmqmlYlmTwDCRfOGQ2NTtBiiMBM6bb3MR2BSqYmGUlcnNe1q4NrTVJ8tvI0okUI3axqlvb0H32qegs/jIKwaPZCcfVVsA/YOakoXwb5Qo=";
/// Password "correct horse battery", salt bytes 00…0f, 100 000 rounds, nonce 2a×12, sealing `CODE`.
const KEY_FILE: &str = r#"{"iterations":100000,"kdf":"pbkdf2-sha256","salt":"AAECAwQFBgcICQoLDA0ODw==","sealed":"KioqKioqKioqKioqqBZD3SR+xHzfiTrg29nQdKWfQgeoDwOOnSorMpEZ1Qq7aL/xdO3ZxTnvt02IHBZ2HesCDnb/nTUHOSGT7KISBILw+ykcaCm0UEavx55/s6Epbdqjdgnh+g+7tYKHNu4=","version":1}"#;

fn secret() -> Vec<u8> {
    (0u8..32).collect()
}

fn created() -> DateTime<Utc> {
    DateTime::from_timestamp(1_767_225_600, 0).unwrap() // 2026-01-01T00:00:00Z
}

fn keyring() -> SyncKeyring {
    SyncKeyring::from_recovery_code(CODE).unwrap()
}

#[test]
fn recovery_code() {
    assert_eq!(SyncRecoveryCode::encode(1, &secret()), CODE);
    // Case-insensitive, O read as 0.
    let (id, s) = SyncRecoveryCode::decode(&CODE.to_lowercase().replace('0', "o")).unwrap();
    assert!(id == 1 && s == secret());
}

#[test]
fn derived_keys() {
    let bundle = SyncKeyring::derive(&secret(), 1, EnvelopeKind::Bundle);
    let manifest = SyncKeyring::derive(&secret(), 1, EnvelopeKind::Manifest);
    assert_eq!(
        hex(&bundle),
        "cbba90ff2ef3d1b7d7d7ad5ba05580233e48b5f3336bc3b60d49c4e30fee9db8"
    );
    assert_eq!(
        hex(&manifest),
        "faea813acff452182053dd053c87033d61f4e6e90dd346c932c47d4a726df42e"
    );
}

#[test]
fn bundle_opens() {
    let data = STANDARD.decode(BUNDLE).unwrap();
    assert_eq!(data[6], 1); // LZFSE
    let (header, records) = SyncBundle::decode(&data, &keyring(), &SyncLimits::default()).unwrap();
    assert!(
        header.key_id == 1
            && header.device_id == DEVICE_ID
            && header.sequence == 7
            && header.previous == 3
            && header.created_at == created()
    );
    assert_eq!(records.len(), 1);
    let r = &records[0];
    assert!(
        r.kind == SyncRecordKind::Snippet
            && r.id == "AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE"
            && r.revision == 2
    );
    assert!(r.modified_at == created() && r.device_id == DEVICE_ID && !r.deleted);
    assert!(r.base_revision == Some(1) && r.base_hash.is_none());
    assert_eq!(r.payload.as_deref(), Some(SNIPPET_PAYLOAD.as_bytes()));
}

#[test]
fn manifest_opens() {
    let data = STANDARD.decode(MANIFEST).unwrap();
    assert_eq!(data[6], 0);
    let (key_id, m) =
        SyncManifest::open(&data, DEVICE_ID, &keyring(), &SyncLimits::default()).unwrap();
    assert_eq!(key_id, 1);
    assert_eq!(
        m,
        SyncManifest {
            device_id: DEVICE_ID.into(),
            name: "Example Mac".into(),
            latest_sequence: 8,
            retired_keys: vec![]
        }
    );
}

#[test]
fn key_file_opens_with_the_password() {
    let salt: Vec<u8> = (0u8..16).collect();
    let key = SyncPassword::derive("correct horse battery", &salt, 100_000);
    assert_eq!(
        hex(&key.key),
        "c8d122ecdb9477cd48a6b1750c5985c0b8b05158d040d20517ccdb49865de436"
    );
    let (code, opened) =
        SyncPassword::open_with_password(KEY_FILE.as_bytes(), "correct horse battery").unwrap();
    assert!(code == CODE && opened == key);
    assert_eq!(
        SyncPassword::open_with_password(KEY_FILE.as_bytes(), "correct horse battery!")
            .unwrap_err(),
        SyncError::WrongPassword
    );
}

#[test]
fn tampered_bundle_is_rejected() {
    let data = flip_byte(&STANDARD.decode(BUNDLE).unwrap(), 12); // sequence is authenticated
    assert_eq!(
        SyncBundle::decode(&data, &keyring(), &SyncLimits::default()).unwrap_err(),
        SyncError::AuthenticationFailed
    );
}

/// A writer check (spec "To check a writer"): what this implementation seals, its reader opens, field by field, and
/// the compressed form is real LZFSE that the decoder used for Mac bundles accepts.
#[test]
fn written_envelopes_reopen() {
    let k = keyring();
    let record = SyncRecord {
        kind: SyncRecordKind::Snippet,
        id: "AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE".into(),
        revision: 2,
        modified_at: created(),
        device_id: DEVICE_ID.into(),
        deleted: false,
        payload: Some(SNIPPET_PAYLOAD.as_bytes().to_vec()),
        base_revision: Some(1),
        base_hash: None,
    };
    let data = SyncBundle::encode(
        std::slice::from_ref(&record),
        DEVICE_ID,
        7,
        3,
        created(),
        &k,
        &SyncLimits::default(),
    )
    .unwrap();
    let mac = STANDARD.decode(BUNDLE).unwrap();
    assert_eq!(
        data[..36 + 32],
        mac[..36 + 32],
        "header bytes match the Mac's"
    );
    let (_, records) = SyncBundle::decode(&data, &k, &SyncLimits::default()).unwrap();
    assert_eq!(records, vec![record]);
}
