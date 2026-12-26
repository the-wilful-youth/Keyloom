//! Port of macos/Tests/KeyloomUpdateTests/UpdateVerifierTests.swift, plus the Linux artifacts extension.

mod common;

use base64::Engine;
use common::*;
use keyloom_update::*;
use std::collections::BTreeMap;

const ARTIFACT: &[u8] = b"Keyloom.zip bytes";

fn manifest_data(version: &str, sha: Option<String>, size: Option<i64>, url: &str) -> Vec<u8> {
    let mut m = manifest(
        version,
        url,
        sha.unwrap_or_else(|| sha_hex(ARTIFACT)),
        size.unwrap_or(ARTIFACT.len() as i64),
        1_800_000_000,
    );
    m.build = 12;
    m.release_notes = "Fixes.".into();
    m.encode()
}

fn default_data() -> Vec<u8> {
    manifest_data(
        "1.2.0",
        None,
        None,
        "https://example.invalid/Keyloom-1.2.0.zip",
    )
}

fn artifact_file() -> tempfile::NamedTempFile {
    let f = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(f.path(), ARTIFACT).unwrap();
    f
}

#[test]
fn round_trip() {
    let key = new_key();
    let data = default_data();
    let v = UpdateVerifier::new(key.verifying_key());
    let m = v.verify_manifest(&data, &sign(&data, &key)).unwrap();
    assert_eq!(m.version, "1.2.0");
    assert_eq!(
        UpdatePolicy::new("1.1.9").evaluate(&m).unwrap().0,
        Decision::Offer
    );
    assert_eq!(
        UpdatePolicy::new("1.2.0").evaluate(&m).unwrap().0,
        Decision::NotNewer
    );
    let file = artifact_file();
    v.verify_artifact(file.path(), &m).unwrap();
}

#[test]
fn tampered_manifest_rejected() {
    let key = new_key();
    let data = default_data();
    let sig = sign(&data, &key);
    let mut tampered = data.clone();
    let i = tampered.iter().position(|b| *b == b'2').unwrap();
    tampered[i] = b'9';
    assert_eq!(
        UpdateVerifier::new(key.verifying_key()).verify_manifest(&tampered, &sig),
        Err(UpdateError::BadSignature)
    );
}

#[test]
fn wrong_key_rejected() {
    let data = default_data();
    let sig = sign(&data, &new_key());
    let other = UpdateVerifier::new(new_key().verifying_key());
    assert_eq!(
        other.verify_manifest(&data, &sig),
        Err(UpdateError::BadSignature)
    );
    assert_eq!(
        other.verify_manifest(&data, "nope"),
        Err(UpdateError::InvalidSignatureEncoding)
    );
}

#[test]
fn signed_but_insecure_url_rejected() {
    let key = new_key();
    let data = manifest_data("1.2.0", None, None, "http://example.invalid/k.zip");
    assert_eq!(
        UpdateVerifier::new(key.verifying_key()).verify_manifest(&data, &sign(&data, &key)),
        Err(UpdateError::InsecureUrl)
    );
}

#[test]
fn hash_and_size_mismatch() {
    let key = new_key();
    let v = UpdateVerifier::new(key.verifying_key());
    let file = artifact_file();

    let bad_hash = manifest_data(
        "1.2.0",
        Some("0".repeat(64)),
        None,
        "https://example.invalid/a.zip",
    );
    let m1 = v
        .verify_manifest(&bad_hash, &sign(&bad_hash, &key))
        .unwrap();
    assert!(matches!(
        v.verify_artifact(file.path(), &m1),
        Err(UpdateError::HashMismatch { .. })
    ));

    let n = ARTIFACT.len() as i64;
    let bad_size = manifest_data("1.2.0", None, Some(n + 1), "https://example.invalid/a.zip");
    let m2 = v
        .verify_manifest(&bad_size, &sign(&bad_size, &key))
        .unwrap();
    assert_eq!(
        v.verify_artifact(file.path(), &m2),
        Err(UpdateError::SizeMismatch {
            expected: n + 1,
            actual: n
        })
    );
}

#[test]
fn public_key_file() {
    // Same file as the Mac build ships: the production key from the 2026-12-07 key ceremony.
    let shipped = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../macos/Packaging/update-public-key.txt"
    ));
    if let Ok(shipped) = shipped {
        assert_eq!(
            shipped, BUNDLED_PUBLIC_KEY_FILE,
            "keep update-public-key.txt identical to macOS"
        );
    }
    let v = UpdateVerifier::bundled().unwrap();
    assert_eq!(
        base64::engine::general_purpose::STANDARD.encode(v.public_key.as_bytes()),
        "ISyX3cFZ7SkGMeh4fJbLNwNRNOMb5LMGOlRcuWH3KaI="
    );
    assert_eq!(
        UpdateVerifier::from_public_key_file("# comment\nPLACEHOLDER\n").unwrap_err(),
        UpdateError::NoPublicKey
    );
    assert_eq!(
        UpdateVerifier::from_public_key_file("# c\nAAAA\n").unwrap_err(),
        UpdateError::InvalidPublicKey
    );
    let key = new_key();
    let text = format!(
        "# comment\n{}\n",
        base64::engine::general_purpose::STANDARD.encode(key.verifying_key().as_bytes())
    );
    let v = UpdateVerifier::from_public_key_file(&text).unwrap();
    assert_eq!(v.public_key, key.verifying_key());
}

// UpdatePolicy (replay, freeze, downgrade, channels)

fn pm(version: &str, published: i64, expires: Option<i64>) -> UpdateManifest {
    let mut m = manifest(
        version,
        "https://example.invalid/k.zip",
        "a".repeat(64),
        1,
        published,
    );
    m.expires_at = expires.map(date);
    m
}

fn policy(current: &str, now: i64) -> UpdatePolicy {
    UpdatePolicy {
        now: date(now),
        ..UpdatePolicy::new(current)
    }
}

#[test]
fn policy_offers_only_newer_versions() {
    let p = policy("1.2.0", 2_000);
    assert_eq!(
        p.evaluate(&pm("1.3.0", 1_000, None)).unwrap().0,
        Decision::Offer
    );
    assert_eq!(
        p.evaluate(&pm("1.2.0", 1_000, None)).unwrap().0,
        Decision::NotNewer
    );
    assert_eq!(
        p.evaluate(&pm("1.1.9", 1_000, None)).unwrap().0,
        Decision::NotNewer
    ); // downgrade never offered
}

#[test]
fn policy_rejects_replayed_older_manifest() {
    let last = UpdateRecord {
        version: "1.3.0".into(),
        published_at: date(1_000),
    };
    let mut p = policy("1.0.0", 5_000);
    p.last_accepted = BTreeMap::from([(Channel::Stable, last)]);
    assert_eq!(
        p.evaluate(&pm("1.2.0", 999, None)),
        Err(UpdateError::StaleManifest)
    );
    let same = p.evaluate(&pm("1.3.0", 1_000, None)).unwrap();
    assert_eq!(same, (Decision::Offer, None)); // same manifest again: fine, nothing to store
    let newer = p.evaluate(&pm("1.4.0", 1_001, None)).unwrap();
    assert_eq!(
        newer.1,
        Some(UpdateRecord {
            version: "1.4.0".into(),
            published_at: date(1_001)
        })
    );
    assert!(
        UpdatePolicy::new("1.0.0")
            .evaluate(&pm("1.2.0", 1, None))
            .unwrap()
            .1
            .is_some()
    ); // first check records
}

#[test]
fn policy_rejects_expired_manifest() {
    let p = policy("1.0.0", 2_000);
    assert_eq!(
        p.evaluate(&pm("1.1.0", 1_000, Some(2_000))),
        Err(UpdateError::Expired(date(2_000)))
    );
    assert_eq!(
        p.evaluate(&pm("1.1.0", 1_000, Some(2_001))).unwrap().0,
        Decision::Offer
    );
}

#[test]
fn policy_separates_prerelease_channel() {
    let stable = UpdatePolicy::new("1.0.0");
    let beta = pm("1.1.0-beta.1", 2_000, None);
    assert_eq!(
        stable.evaluate(&beta).unwrap(),
        (Decision::IgnoredPrerelease, None)
    ); // never recorded
    let mut opted_in = stable.clone();
    opted_in.include_prereleases = true;
    assert_eq!(opted_in.evaluate(&beta).unwrap().0, Decision::Offer);
    // A beta accepted later than the stable release doesn't make the stable manifest stale.
    opted_in.last_accepted = BTreeMap::from([(
        Channel::Prerelease,
        UpdateRecord {
            version: "1.1.0-beta.1".into(),
            published_at: date(2_000),
        },
    )]);
    assert_eq!(
        opted_in.evaluate(&pm("1.0.1", 1_500, None)).unwrap().0,
        Decision::Offer
    );
    assert_eq!(
        opted_in.evaluate(&pm("1.1.0-beta.0", 1_999, None)),
        Err(UpdateError::StaleManifest)
    );
}

#[test]
fn expires_at_round_trips_and_is_optional() {
    let key = new_key();
    let v = UpdateVerifier::new(key.verifying_key());
    let data = pm("1.1.0", 1_000, Some(9_000)).encode();
    assert_eq!(
        v.verify_manifest(&data, &sign(&data, &key))
            .unwrap()
            .expires_at,
        Some(date(9_000))
    );
    let old = default_data(); // no expiresAt key at all
    assert!(!String::from_utf8_lossy(&old).contains("expiresAt"));
    assert_eq!(
        v.verify_manifest(&old, &sign(&old, &key))
            .unwrap()
            .expires_at,
        None
    );
}

#[test]
fn non_ascii_hex_rejected() {
    let key = new_key();
    let data = manifest_data(
        "1.2.0",
        Some("\u{FF10}".repeat(64)),
        None,
        "https://x.invalid/a.zip",
    ); // full-width zero
    assert_eq!(
        UpdateVerifier::new(key.verifying_key()).verify_manifest(&data, &sign(&data, &key)),
        Err(UpdateError::MalformedManifest(
            "size or sha256 invalid".into()
        ))
    );
}

#[test]
fn record_and_channel_serialize_for_settings() {
    let floor = BTreeMap::from([(
        Channel::Prerelease,
        UpdateRecord {
            version: "1.0.0-beta.1".into(),
            published_at: date(0),
        },
    )]);
    let json = serde_json::to_string(&floor).unwrap();
    assert_eq!(
        json,
        r#"{"prerelease":{"version":"1.0.0-beta.1","publishedAt":"1970-01-01T00:00:00Z"}}"#
    );
    assert_eq!(
        serde_json::from_str::<BTreeMap<Channel, UpdateRecord>>(&json).unwrap(),
        floor
    );
}

// Linux: the signed artifacts list

fn linux_manifest() -> UpdateManifest {
    let mut m = pm("0.2.0", 1_000, None);
    let a = |format, arch, name: &str| Artifact {
        format,
        arch,
        url: format!(
            "https://github.com/the-wilful-youth/Keyloom/releases/download/linux-v0.2.0/{name}"
        )
        .parse()
        .unwrap(),
        sha256: sha_hex(name.as_bytes()),
        size: name.len() as i64,
    };
    m.artifacts = vec![
        a(PackageFormat::Deb, Arch::X86_64, "keyloom_0.2.0_amd64.deb"),
        a(PackageFormat::Deb, Arch::Aarch64, "keyloom_0.2.0_arm64.deb"),
        a(
            PackageFormat::Rpm,
            Arch::X86_64,
            "keyloom-0.2.0-1.x86_64.rpm",
        ),
        a(
            PackageFormat::TarGz,
            Arch::Aarch64,
            "keyloom-0.2.0-aarch64.tar.gz",
        ),
    ];
    m
}

#[test]
fn artifacts_are_signed_validated_and_selected() {
    let key = new_key();
    let v = UpdateVerifier::new(key.verifying_key());
    let data = linux_manifest().encode();
    let text = String::from_utf8_lossy(&data);
    assert!(text.contains(r#""format": "tar.gz""#) && text.contains(r#""arch": "aarch64""#));
    let m = v.verify_manifest(&data, &sign(&data, &key)).unwrap();
    assert_eq!(m, linux_manifest());
    let deb = m.artifact(Arch::Aarch64, PackageFormat::Deb).unwrap();
    assert!(deb.url.as_str().ends_with("arm64.deb"));
    assert!(m.artifact(Arch::X86_64, PackageFormat::TarGz).is_none());
    assert!(m.artifact(Arch::Unknown, PackageFormat::Deb).is_none());

    // The pinned artifact verifies like the default one.
    let f = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(f.path(), "keyloom_0.2.0_arm64.deb").unwrap();
    v.verify_artifact(f.path(), deb).unwrap();
    let rpm = m.artifact(Arch::X86_64, PackageFormat::Rpm).unwrap();
    assert!(matches!(
        v.verify_artifact(f.path(), rpm),
        Err(UpdateError::SizeMismatch { .. })
    ));

    // A tampered artifact entry breaks the signature.
    let tampered = text.replace("arm64.deb", "arm64.deX");
    assert_eq!(
        v.verify_manifest(tampered.as_bytes(), &sign(&data, &key)),
        Err(UpdateError::BadSignature)
    );
}

#[test]
fn invalid_artifacts_are_rejected() {
    let key = new_key();
    let v = UpdateVerifier::new(key.verifying_key());
    let check = |edit: &dyn Fn(&mut UpdateManifest)| {
        let mut m = linux_manifest();
        edit(&mut m);
        let data = m.encode();
        v.verify_manifest(&data, &sign(&data, &key))
    };
    assert_eq!(
        check(&|m| m.artifacts[1].url = "http://github.com/x.deb".parse().unwrap()),
        Err(UpdateError::InsecureUrl)
    );
    assert_eq!(
        check(&|m| m.artifacts[0].sha256 = "xyz".into()),
        Err(UpdateError::MalformedManifest(
            "size or sha256 invalid".into()
        ))
    );
    assert_eq!(
        check(&|m| m.artifacts[2].size = 0),
        Err(UpdateError::MalformedManifest(
            "size or sha256 invalid".into()
        ))
    );
    assert_eq!(
        check(&|m| m.artifacts[1].arch = Arch::X86_64),
        Err(UpdateError::MalformedManifest(
            "two artifacts for deb x86_64".into()
        ))
    );
}

#[test]
fn unknown_formats_and_architectures_are_skipped_not_fatal() {
    let key = new_key();
    let v = UpdateVerifier::new(key.verifying_key());
    let text = String::from_utf8(linux_manifest().encode()).unwrap();
    let newer = text
        .replacen(r#""format": "rpm""#, r#""format": "appimage""#, 1)
        .replacen(r#""arch": "aarch64""#, r#""arch": "riscv64""#, 1);
    let m = v
        .verify_manifest(newer.as_bytes(), &sign(newer.as_bytes(), &key))
        .unwrap();
    assert_eq!(m.artifacts[2].format, PackageFormat::Unknown);
    assert_eq!(m.artifacts[1].arch, Arch::Unknown);
    assert!(m.artifact(Arch::X86_64, PackageFormat::Rpm).is_none());
    assert!(m.artifact(Arch::X86_64, PackageFormat::Deb).is_some());
}

#[test]
fn mac_manifest_decodes_without_artifacts() {
    let key = new_key();
    let data = default_data();
    let m = UpdateVerifier::new(key.verifying_key())
        .verify_manifest(&data, &sign(&data, &key))
        .unwrap();
    assert!(m.artifacts.is_empty());
    assert!(m.artifact_for_this_system().is_none());
}
