//! Port of SyncCryptoTests.swift, plus the pairing-code variants from DataIntegrityTests.swift and LZFSE bounds.

use std::collections::HashSet;

use chrono::DateTime;

use super::support::flip_byte;
use crate::crypto::{compress, decompress};
use crate::*;

fn sample_records(n: usize) -> Vec<SyncRecord> {
    (0..n)
        .map(|i| SyncRecord {
            kind: SyncRecordKind::Snippet,
            id: format!("s{i}"),
            revision: i as i64 + 1,
            modified_at: DateTime::from_timestamp(1_700_000_000, 0).unwrap(),
            device_id: "A".into(),
            deleted: false,
            payload: Some("hello ".repeat(50).into_bytes()),
            base_revision: None,
            base_hash: None,
        })
        .collect()
}

fn sealed_bundle(keyring: &SyncKeyring, limits: &SyncLimits) -> Result<Vec<u8>, SyncError> {
    SyncBundle::encode(
        &sample_records(3),
        "A",
        7,
        3,
        DateTime::from_timestamp(1_700_000_000, 0).unwrap(),
        keyring,
        limits,
    )
}

fn decode(
    data: &[u8],
    keyring: &SyncKeyring,
) -> Result<(SyncEnvelopeHeader, Vec<SyncRecord>), SyncError> {
    SyncBundle::decode(data, keyring, &SyncLimits::default())
}

#[test]
fn bundle_round_trip_compresses_and_authenticates_header() {
    let keyring = SyncKeyring::generate();
    let data = sealed_bundle(&keyring, &SyncLimits::default()).unwrap();
    assert_eq!(&data[..4], b"KLSB");
    assert_eq!(data[6], 1); // repetitive JSON compresses
    assert!(data.len() < serde_json::to_vec(&sample_records(3)).unwrap().len());
    let (header, records) = decode(&data, &keyring).unwrap();
    assert_eq!(records, sample_records(3));
    assert_eq!(
        header,
        SyncEnvelopeHeader {
            kind: EnvelopeKind::Bundle,
            key_id: 1,
            device_id: "A".into(),
            sequence: 7,
            previous: 3,
            created_at: DateTime::from_timestamp(1_700_000_000, 0).unwrap(),
        }
    );
}

#[test]
fn tampering_anywhere_fails_authentication() {
    let keyring = SyncKeyring::generate();
    let data = sealed_bundle(&keyring, &SyncLimits::default()).unwrap();
    let header_end = SyncEnvelope::FIXED_HEADER + 1;
    // flags, seq, prev, date, nonce, ciphertext, tag
    for index in [
        6,
        12,
        20,
        28,
        header_end + 3,
        header_end + 20,
        data.len() - 1,
    ] {
        assert_eq!(
            decode(&flip_byte(&data, index), &keyring).unwrap_err(),
            SyncError::AuthenticationFailed,
            "byte {index}"
        );
    }
    assert_eq!(
        decode(&flip_byte(&data, 0), &keyring).unwrap_err(),
        SyncError::BadMagic
    );
    assert_eq!(
        decode(&flip_byte(&data, 4), &keyring).unwrap_err(),
        SyncError::UnsupportedVersion(0)
    );
    assert_eq!(
        decode(&flip_byte(&data, 5), &keyring).unwrap_err(),
        SyncError::WrongKind
    );
    let mut renamed = data.clone();
    renamed[header_end - 1] = b'B'; // device id is authenticated too
    assert_eq!(
        decode(&renamed, &keyring).unwrap_err(),
        SyncError::AuthenticationFailed
    );
    let mut flags = data.clone();
    flags[6] |= 2;
    assert_eq!(
        decode(&flags, &keyring).unwrap_err(),
        SyncError::Malformed("unknown flags".into())
    );
    assert_eq!(
        decode(&flip_byte(&data, 11), &keyring).unwrap_err(),
        SyncError::UnknownKey(0)
    );
    assert_eq!(
        decode(&data[..header_end + 10], &keyring).unwrap_err(),
        SyncError::Malformed("truncated".into())
    );
    assert_eq!(
        decode(&data[..20], &keyring).unwrap_err(),
        SyncError::Malformed("truncated header".into())
    );
}

#[test]
fn wrong_key_and_unknown_epoch_are_rejected() {
    let data = sealed_bundle(&SyncKeyring::generate(), &SyncLimits::default()).unwrap();
    assert_eq!(
        decode(&data, &SyncKeyring::generate()).unwrap_err(),
        SyncError::AuthenticationFailed
    );
    let rotated =
        sealed_bundle(&SyncKeyring::generate().rotated(), &SyncLimits::default()).unwrap();
    assert_eq!(
        decode(&rotated, &SyncKeyring::generate()).unwrap_err(),
        SyncError::UnknownKey(2)
    );
}

#[test]
fn size_limits_are_enforced() {
    let keyring = SyncKeyring::generate();
    let small = SyncLimits {
        max_records_per_bundle: 2,
        ..SyncLimits::default()
    };
    assert_eq!(
        sealed_bundle(&keyring, &small).unwrap_err(),
        SyncError::Oversize
    );
    let data = sealed_bundle(&keyring, &SyncLimits::default()).unwrap();
    let small = SyncLimits {
        max_envelope_bytes: data.len() - 1,
        ..SyncLimits::default()
    };
    assert_eq!(
        SyncBundle::decode(&data, &keyring, &small).unwrap_err(),
        SyncError::Oversize
    );
    // The compressed body would expand beyond this.
    let small = SyncLimits {
        max_plaintext_bytes: 100,
        ..SyncLimits::default()
    };
    assert_eq!(
        SyncBundle::decode(&data, &keyring, &small).unwrap_err(),
        SyncError::Oversize
    );
}

#[test]
fn recovery_code_round_trip_and_errors() {
    let keyring = SyncKeyring::generate().rotated();
    let code = keyring.recovery_code();
    assert_eq!(code.chars().count(), 64 + 15);
    assert!(code.split('-').all(|g| g.len() == 4));
    let paired = SyncKeyring::from_recovery_code(&code.to_lowercase().replace('-', " ")).unwrap();
    assert_eq!(paired.current_key_id(), 2);
    assert_eq!(paired.secret(2), keyring.secret(2));
    assert!(paired.description().contains("current: 2"));
    assert!(!format!("{paired:?}").contains(&code)); // never prints secrets

    // Crockford aliases: O→0, I/L→1.
    let aliased = code.replace('0', "O").replace('1', "l");
    assert_eq!(
        SyncRecoveryCode::decode(&aliased).unwrap().1,
        keyring.secret(2).unwrap()
    );

    let mut chars: Vec<char> = code.chars().collect();
    let i = chars.iter().position(|&c| c != '-').unwrap();
    chars[i] = if chars[i] == 'A' { 'B' } else { 'A' };
    let changed: String = chars.into_iter().collect();
    assert_eq!(
        SyncRecoveryCode::decode(&changed).unwrap_err(),
        RecoveryCodeError::ChecksumMismatch
    );
    assert_eq!(
        SyncRecoveryCode::decode(&code[..code.len() - 1]).unwrap_err(),
        RecoveryCodeError::WrongLength(63)
    );
    assert_eq!(
        SyncRecoveryCode::decode(&format!("U{}", &code[1..])).unwrap_err(),
        RecoveryCodeError::InvalidCharacter("U".into())
    );
}

/// DataIntegrityTests.pairingAcceptsCodeVariantsAndRejectsAWrongCodeWithoutSideEffects (keyring part).
#[test]
fn pairing_accepts_code_variants_and_rejects_wrong_codes() {
    let code = SyncKeyring::generate().recovery_code();
    let a = SyncKeyring::from_recovery_code(&code).unwrap();
    let b = SyncKeyring::from_recovery_code(&code.to_lowercase().replace('-', " ")).unwrap();
    let c_text = format!(
        "  {}\n",
        code.replace('-', "").replace('0', "o").replace('1', "l")
    );
    let c = SyncKeyring::from_recovery_code(&c_text).unwrap();
    assert!(a == b && a == c);

    let mut chars: Vec<char> = code.chars().collect();
    let i = chars.iter().position(|&c| c != '-').unwrap();
    chars[i] = if chars[i] == 'A' { 'B' } else { 'A' };
    let first = &code[..1];
    for bad in [
        chars.into_iter().collect::<String>(),
        code[..code.len() - 4].to_string(),
        code.replace(first, "U"),
    ] {
        assert!(SyncKeyring::from_recovery_code(&bad).is_err(), "{bad}");
    }
}

#[test]
fn adopting_rotated_code_keeps_old_epochs_and_rejects_foreign_groups() {
    let a = SyncKeyring::generate();
    let b = SyncKeyring::from_recovery_code(&a.recovery_code()).unwrap();
    let a2 = a.rotated();
    let b2 = b.adopting(&a2.recovery_code()).unwrap();
    assert!(b2.current_key_id() == 2 && b2.key_ids() == vec![1, 2]);
    assert_eq!(b2.adopting(&a.recovery_code()).unwrap(), b2); // no downgrade
    assert_eq!(
        b.adopting(&SyncKeyring::generate().recovery_code())
            .unwrap_err(),
        SyncError::KeyIdCollision(1)
    );
}

#[test]
fn keyring_derives_distinct_keys_per_purpose_and_epoch() {
    let k = SyncKeyring::generate().rotated();
    let keys: HashSet<[u8; 32]> = [
        k.key(1, EnvelopeKind::Bundle),
        k.key(1, EnvelopeKind::Manifest),
        k.key(2, EnvelopeKind::Bundle),
    ]
    .into_iter()
    .map(Option::unwrap)
    .collect();
    assert_eq!(keys.len(), 3);
    assert!(k.key(3, EnvelopeKind::Bundle).is_none());
}

#[test]
fn device_id_validation() {
    assert!(is_valid_sync_device_id(
        "6F1C2A9E-1B2C-4D5E-8F90-ABCDEF012345"
    ));
    let long = "a".repeat(65);
    for bad in ["", "..", "a/b", ".hidden", "-x", long.as_str(), "é"] {
        assert!(!is_valid_sync_device_id(bad), "{bad}");
    }
}

#[test]
fn keyring_json_round_trips_and_merges_retired_epochs() {
    let k = SyncKeyring::generate().rotated().rotated();
    let json = serde_json::to_string(&k).unwrap();
    assert!(json.contains("\"currentKeyID\":3") && !json.contains("password"));
    assert_eq!(serde_json::from_str::<SyncKeyring>(&json).unwrap(), k);

    let mut joined = SyncKeyring::from_recovery_code(&k.recovery_code()).unwrap();
    assert_eq!(joined.key_ids(), vec![3]);
    assert!(joined.merge_retired(&k.retired_epochs()));
    assert!(!joined.merge_retired(&k.retired_epochs())); // never replaced
    assert_eq!(joined.comparison_digest(), k.comparison_digest());
    let mut bogus = k.retired_epochs();
    bogus[0].id = 9; // only ids below the current one
    assert!(
        !SyncKeyring::from_recovery_code(&k.recovery_code())
            .unwrap()
            .merge_retired(&bogus[..1])
    );
}

#[test]
fn lzfse_round_trips_and_bounds_output() {
    let input = "Keyloom snippet ".repeat(4000).into_bytes();
    let packed = compress(&input).unwrap();
    assert!(packed.len() < input.len());
    assert_eq!(decompress(&packed, input.len()).unwrap(), input);
    assert_eq!(
        decompress(&packed, input.len() - 1).unwrap_err(),
        SyncError::Oversize
    );
    assert_eq!(
        decompress(&[], 10).unwrap_err(),
        SyncError::Malformed("empty compressed payload".into())
    );
    assert!(matches!(
        decompress(b"not lzfse at all", 100),
        Err(SyncError::Malformed(_))
    ));
    assert!(compress(&[]).is_none());
    // Random bytes don't compress: sent uncompressed.
    assert!(compress(&crate::crypto::random_bytes(256)).is_none());
}
