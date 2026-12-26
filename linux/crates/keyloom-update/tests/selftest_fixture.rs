//! Port of macos/Tests/KeyloomUpdateTests/SelftestFixtureTests.swift. Driven by the Mac's
//! Scripts/update-signing-selftest.sh fixtures (signed with a DISPOSABLE key by the real signing script); skipped
//! unless KEYLOOM_UPD_SELFTEST_DIR is set. Uses only the public keyloom-update API.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use keyloom_update::*;
use std::path::PathBuf;

#[test]
fn signed_fixture_selftest() {
    let Some(dir) = std::env::var_os("KEYLOOM_UPD_SELFTEST_DIR").map(PathBuf::from) else {
        return; // run via the selftest script
    };
    let data = |name: &str| std::fs::read(dir.join(name)).unwrap();
    let text = |name: &str| String::from_utf8_lossy(&data(name)).into_owned();
    let now = chrono::Utc::now();
    let policy = |current: &str| UpdatePolicy {
        now,
        ..UpdatePolicy::new(current)
    };

    let v =
        UpdateVerifier::from_public_key_file(&text("keys/keyloom-update-public-key.b64")).unwrap();
    let verified = |name: &str| v.verify_manifest(&data(name), &text(&format!("{name}.sig")));
    let artifact = dir.join("artifact.zip");

    // 1. Valid signature, offered, artifact matches.
    let m = verified("manifest.json").unwrap();
    let (decision, record) = policy("0.9.0").evaluate(&m).unwrap();
    assert!(decision == Decision::Offer && record.is_some());
    v.verify_artifact(&artifact, &m).unwrap();

    // 2. Invalid signatures.
    assert_eq!(
        v.verify_manifest(&data("manifest.json"), &text("wrongkey.json.sig")),
        Err(UpdateError::BadSignature)
    );
    let mut sig = B64.decode(text("manifest.json.sig").trim()).unwrap();
    sig[10] ^= 0x01;
    assert_eq!(
        v.verify_manifest(&data("manifest.json"), &B64.encode(&sig)),
        Err(UpdateError::BadSignature)
    );

    // 3. Tampered manifest fields (signature over exact bytes).
    let raw = text("manifest.json");
    for (from, to) in [
        ("\"1.0.0\"".to_string(), "\"9.0.0\"".to_string()),
        (
            format!("\"size\":{}", m.size),
            format!("\"size\":{}", m.size + 1),
        ),
        (m.sha256.clone(), "0".repeat(64)),
    ] {
        assert!(raw.contains(&from), "fixture lacks {from}");
        assert_eq!(
            v.verify_manifest(
                raw.replace(&from, &to).as_bytes(),
                &text("manifest.json.sig")
            ),
            Err(UpdateError::BadSignature)
        );
    }

    // 4. Tampered artifact and declared-size mismatches.
    assert!(matches!(
        v.verify_artifact(&dir.join("artifact-tampered.zip"), &m),
        Err(UpdateError::HashMismatch { .. })
    ));
    assert_eq!(
        v.verify_artifact(&dir.join("artifact-long.zip"), &m),
        Err(UpdateError::SizeMismatch {
            expected: m.size,
            actual: m.size + 1
        })
    );
    let wrong_size = verified("size-mismatch.json").unwrap();
    assert_eq!(
        v.verify_artifact(&artifact, &wrong_size),
        Err(UpdateError::SizeMismatch {
            expected: m.size + 1,
            actual: m.size
        })
    );

    // 5. Replay: an older, validly signed manifest after the newer one was recorded.
    let floor = std::collections::BTreeMap::from([(Channel::Stable, record.unwrap())]);
    let older = verified("older.json").unwrap();
    let with_floor = |current: &str| UpdatePolicy {
        last_accepted: floor.clone(),
        ..policy(current)
    };
    assert_eq!(
        with_floor("0.9.0").evaluate(&older),
        Err(UpdateError::StaleManifest)
    );

    // 6. Downgrade: newer publishedAt, lower version than running -> never offered.
    let down = verified("downgrade.json").unwrap();
    assert_eq!(
        with_floor("1.0.0").evaluate(&down).unwrap().0,
        Decision::NotNewer
    );

    // 7. Expired.
    let expired = UpdatePolicy {
        now: m.expires_at.unwrap() + chrono::Duration::seconds(1),
        ..UpdatePolicy::new("0.9.0")
    };
    assert!(matches!(expired.evaluate(&m), Err(UpdateError::Expired(_))));

    // 8. Beta channel.
    let beta = verified("beta.json").unwrap();
    assert_eq!(
        policy("0.9.0").evaluate(&beta).unwrap().0,
        Decision::IgnoredPrerelease
    );
    let opted = UpdatePolicy {
        include_prereleases: true,
        ..policy("0.9.0")
    };
    assert_eq!(opted.evaluate(&beta).unwrap().0, Decision::Offer);
    assert_eq!(
        policy("1.0.0-beta.1").evaluate(&m).unwrap().0,
        Decision::Offer
    );
}
