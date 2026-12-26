//! Release discovery (the Linux counterpart of the Mac's UpdateCheckerTests discovery cases): only `linux-v` tags,
//! channels, paging, asset host allow-list, version must equal the tag, and one whole `check`.

mod common;

use common::*;
use keyloom_update::*;
use serde_json::json;
use std::collections::{BTreeMap, HashMap};
use url::Url;

const DL: &str = "https://github.com/the-wilful-youth/Keyloom/releases/download";

fn release(tag: &str, prerelease: bool, draft: bool) -> serde_json::Value {
    json!({
        "tag_name": tag, "draft": draft, "prerelease": prerelease, "id": 1, "name": "ignored",
        "assets": [
            {"name": "manifest.json", "browser_download_url": format!("{DL}/{tag}/manifest.json")},
            {"name": "manifest.json.sig", "browser_download_url": format!("{DL}/{tag}/manifest.json.sig")},
        ]
    })
}

/// Serves release-list pages and asset bodies from memory; records every URL requested.
struct Fake {
    pages: Vec<serde_json::Value>,
    files: HashMap<String, Vec<u8>>,
    requested: Vec<String>,
}

impl Fake {
    fn new(releases: Vec<serde_json::Value>) -> Self {
        let pages = releases
            .chunks(PER_PAGE)
            .map(|c| json!(c))
            .collect::<Vec<_>>();
        Fake {
            pages: if pages.is_empty() {
                vec![json!([])]
            } else {
                pages
            },
            files: HashMap::new(),
            requested: Vec::new(),
        }
    }

    fn fetch(&mut self, url: &Url) -> Result<Vec<u8>, ReleaseError> {
        self.requested.push(url.to_string());
        if url.as_str().starts_with(RELEASES_API) {
            let page: usize = url
                .query_pairs()
                .find(|(k, _)| k == "page")
                .map(|(_, v)| v.parse().unwrap())
                .unwrap();
            return Ok(self
                .pages
                .get(page - 1)
                .cloned()
                .unwrap_or(json!([]))
                .to_string()
                .into_bytes());
        }
        self.files
            .get(url.as_str())
            .cloned()
            .ok_or(ReleaseError::Http(404))
    }

    fn publish(&mut self, tag: &str, data: Vec<u8>, sig: String) {
        self.files.insert(format!("{DL}/{tag}/manifest.json"), data);
        self.files
            .insert(format!("{DL}/{tag}/manifest.json.sig"), sig.into_bytes());
    }
}

fn newest(fake: &mut Fake, current: &str, pre: bool) -> Option<String> {
    newest_eligible_release(&mut |u| fake.fetch(u), current, pre)
        .unwrap()
        .map(|(r, v)| format!("{} {v}", r.tag_name))
}

#[test]
fn only_linux_tags_are_considered() {
    assert_eq!(
        tag_version("linux-v1.2.3"),
        SemanticVersion::parse("1.2.3").ok()
    );
    assert_eq!(
        tag_version("linux-v0.1.0-alpha.1").unwrap().to_string(),
        "0.1.0-alpha.1"
    );
    for other in [
        "v9.0.0",
        "1.0.0",
        "linux-1.0.0",
        "linux-vv1.0.0",
        "linux-v",
        "linux-vx",
        "windows-v2.0.0",
    ] {
        assert_eq!(tag_version(other), None, "{other}");
    }
    let mut fake = Fake::new(vec![
        release("v9.0.0", false, false),
        release("linux-v0.2.0", false, false),
        release("windows-v3.0.0", false, false),
    ]);
    assert_eq!(
        newest(&mut fake, "0.1.0", false).as_deref(),
        Some("linux-v0.2.0 0.2.0")
    );
}

#[test]
fn channels_drafts_and_versions() {
    let releases = vec![
        release("linux-v0.3.0-beta.1", true, false),
        release("linux-v0.4.0", false, true), // draft: never
        release("linux-v0.2.5-rc.1", false, false), // SemVer prerelease not flagged: stable builds skip it
        release("linux-v0.2.0", false, false),
        release("linux-v0.1.0", false, false),
    ];
    let mut fake = Fake::new(releases);
    assert_eq!(
        newest(&mut fake, "0.1.0", false).as_deref(),
        Some("linux-v0.2.0 0.2.0")
    );
    assert_eq!(
        newest(&mut fake, "0.1.0", true).as_deref(),
        Some("linux-v0.3.0-beta.1 0.3.0-beta.1")
    );
    assert_eq!(newest(&mut fake, "0.2.0", false), None); // equal: up to date
    assert_eq!(newest(&mut fake, "0.9.0", true), None); // never a downgrade
    // A beta build moves to the final release.
    let mut fake = Fake::new(vec![
        release("linux-v0.1.0", false, false),
        release("linux-v0.1.0-alpha.1", true, false),
    ]);
    assert_eq!(
        newest(&mut fake, "0.1.0-alpha.1", true).as_deref(),
        Some("linux-v0.1.0 0.1.0")
    );
}

#[test]
fn every_page_is_read_and_paging_stops_early() {
    // 30 betas created after the stable release push it onto page 2.
    let mut releases: Vec<_> = (0..PER_PAGE)
        .map(|i| release(&format!("linux-v0.5.0-beta.{i}"), true, false))
        .collect();
    releases.push(release("linux-v0.4.0", false, false));
    let mut fake = Fake::new(releases);
    assert_eq!(
        newest(&mut fake, "0.1.0", false).as_deref(),
        Some("linux-v0.4.0 0.4.0")
    );
    assert_eq!(fake.requested.len(), 2);
    assert!(fake.requested[0].ends_with("?per_page=30&page=1"));

    let mut fake = Fake::new(vec![release("linux-v0.2.0", false, false)]);
    newest(&mut fake, "0.1.0", false);
    assert_eq!(fake.requested.len(), 1);

    // At most MAX_PAGES pages.
    let full: Vec<_> = (0..PER_PAGE * 7)
        .map(|i| release(&format!("linux-v0.0.{i}"), false, false))
        .collect();
    let mut fake = Fake::new(full);
    newest(&mut fake, "0.0.0", false);
    assert_eq!(fake.requested.len(), MAX_PAGES);
}

#[test]
fn malformed_lists_and_http_errors() {
    let bad = |body: &'static str| {
        newest_eligible_release(&mut |_| Ok(body.as_bytes().to_vec()), "0.1.0", false).unwrap_err()
    };
    assert_eq!(
        bad("not json"),
        CheckError::Release(ReleaseError::MalformedReleaseList)
    );
    assert_eq!(
        bad(r#"{"message":"API rate limit exceeded"}"#),
        CheckError::Release(ReleaseError::MalformedReleaseList)
    );
    let r =
        newest_eligible_release(&mut |_| Err(ReleaseError::Http(403)), "0.1.0", false).unwrap_err();
    assert_eq!(r, CheckError::Release(ReleaseError::Http(403)));
    assert!(describe(&r).contains("limit for update checks"));
    let huge = vec![b' '; MAX_MANIFEST_BYTES + 1];
    let r = newest_eligible_release(&mut |_| Ok(huge.clone()), "0.1.0", false).unwrap_err();
    assert_eq!(r, CheckError::Release(ReleaseError::MalformedReleaseList));
    assert!(matches!(
        newest_eligible_release(&mut |_| Ok(b"[]".to_vec()), "nope", false),
        Err(CheckError::Update(UpdateError::InvalidVersion(_)))
    ));
}

#[test]
fn asset_urls_must_be_https_on_github() {
    let mk = |url: &str| Release {
        tag_name: "linux-v1.0.0".into(),
        draft: false,
        prerelease: false,
        assets: vec![Asset {
            name: MANIFEST_ASSET.into(),
            browser_download_url: url.parse().unwrap(),
        }],
    };
    assert!(asset_url(&mk("https://github.com/a/manifest.json"), MANIFEST_ASSET).is_ok());
    assert!(
        asset_url(
            &mk("https://objects.githubusercontent.com/x"),
            MANIFEST_ASSET
        )
        .is_ok()
    );
    assert!(asset_url(&mk("https://GitHub.com/x"), MANIFEST_ASSET).is_ok());
    for bad in [
        "http://github.com/x",
        "https://github.com:8443/x",
        "https://user@github.com/x",
        "https://evil.example/x",
        "https://github.com.evil.example/x",
    ] {
        assert_eq!(
            asset_url(&mk(bad), MANIFEST_ASSET),
            Err(ReleaseError::UntrustedAssetUrl),
            "{bad}"
        );
    }
    assert_eq!(
        asset_url(&mk("https://github.com/x"), SIGNATURE_ASSET),
        Err(ReleaseError::Incomplete("linux-v1.0.0".into()))
    );
}

fn signed_linux_manifest(
    version: &str,
    published: i64,
    key: &ed25519_dalek::SigningKey,
) -> (Vec<u8>, String) {
    let mut m = manifest(
        version,
        &format!("{DL}/linux-v{version}/keyloom.tar.gz"),
        "b".repeat(64),
        10,
        published,
    );
    m.artifacts = vec![Artifact {
        format: PackageFormat::Deb,
        arch: Arch::X86_64,
        url: format!("{DL}/linux-v{version}/keyloom_amd64.deb")
            .parse()
            .unwrap(),
        sha256: "c".repeat(64),
        size: 20,
    }];
    let data = m.encode();
    let sig = sign(&data, key);
    (data, sig)
}

#[test]
fn whole_check_verifies_and_records() {
    let key = new_key();
    let v = UpdateVerifier::new(key.verifying_key());
    let mut fake = Fake::new(vec![
        release("linux-v0.2.0", false, false),
        release("v5.0.0", false, false),
    ]);
    let (data, sig) = signed_linux_manifest("0.2.0", 1_000, &key);
    fake.publish("linux-v0.2.0", data, sig);
    let found = check(
        &v,
        "0.1.0",
        false,
        &BTreeMap::new(),
        date(2_000),
        &mut |u| fake.fetch(u),
    )
    .unwrap()
    .unwrap();
    assert_eq!(found.decision, Decision::Offer);
    assert_eq!(found.manifest.artifacts.len(), 1);
    let (channel, record) = found.record.unwrap();
    assert_eq!(channel, Channel::Stable);
    assert_eq!(record.version, "0.2.0");
    // The Mac release and its assets were never fetched.
    assert!(fake.requested.iter().all(|u| !u.contains("/v5.0.0/")));

    // Up to date: no assets fetched at all.
    let mut fake2 = Fake::new(vec![release("linux-v0.2.0", false, false)]);
    assert_eq!(
        check(
            &v,
            "0.2.0",
            false,
            &BTreeMap::new(),
            date(2_000),
            &mut |u| fake2.fetch(u)
        ),
        Ok(None)
    );
    assert_eq!(fake2.requested.len(), 1);
}

#[test]
fn manifest_must_match_its_tag_and_key() {
    let key = new_key();
    let v = UpdateVerifier::new(key.verifying_key());
    // A validly signed older manifest attached to a newer tag.
    let mut fake = Fake::new(vec![release("linux-v0.3.0", false, false)]);
    let (data, sig) = signed_linux_manifest("0.2.0", 1_000, &key);
    fake.publish("linux-v0.3.0", data, sig);
    let e = check(
        &v,
        "0.1.0",
        false,
        &BTreeMap::new(),
        date(2_000),
        &mut |u| fake.fetch(u),
    )
    .unwrap_err();
    assert_eq!(
        e,
        CheckError::Release(ReleaseError::VersionMismatch {
            tag: "0.3.0".into(),
            manifest: "0.2.0".into()
        })
    );
    assert_eq!(
        describe(&e),
        "The signed update information (0.2.0) doesn't match release 0.3.0. Nothing was downloaded."
    );

    // Signed by another key.
    let mut fake = Fake::new(vec![release("linux-v0.3.0", false, false)]);
    let (data, sig) = signed_linux_manifest("0.3.0", 1_000, &new_key());
    fake.publish("linux-v0.3.0", data, sig);
    let e = check(
        &v,
        "0.1.0",
        false,
        &BTreeMap::new(),
        date(2_000),
        &mut |u| fake.fetch(u),
    )
    .unwrap_err();
    assert_eq!(e, CheckError::Update(UpdateError::BadSignature));

    // Missing signature asset: no fallback to an older release.
    let mut rel = release("linux-v0.3.0", false, false);
    rel["assets"].as_array_mut().unwrap().pop();
    let mut fake = Fake::new(vec![rel, release("linux-v0.2.0", false, false)]);
    let e = check(
        &v,
        "0.1.0",
        false,
        &BTreeMap::new(),
        date(2_000),
        &mut |u| fake.fetch(u),
    )
    .unwrap_err();
    assert_eq!(
        e,
        CheckError::Release(ReleaseError::Incomplete("linux-v0.3.0".into()))
    );

    // Oversized signature.
    let mut fake = Fake::new(vec![release("linux-v0.3.0", false, false)]);
    let (data, _) = signed_linux_manifest("0.3.0", 1_000, &key);
    fake.publish("linux-v0.3.0", data, "A".repeat(MAX_SIGNATURE_BYTES + 1));
    let e = check(
        &v,
        "0.1.0",
        false,
        &BTreeMap::new(),
        date(2_000),
        &mut |u| fake.fetch(u),
    )
    .unwrap_err();
    assert_eq!(
        e,
        CheckError::Update(UpdateError::MalformedManifest("too large".into()))
    );
}

#[test]
fn replayed_manifest_is_rejected_by_the_floor() {
    let key = new_key();
    let v = UpdateVerifier::new(key.verifying_key());
    let mut fake = Fake::new(vec![release("linux-v0.2.0", false, false)]);
    let (data, sig) = signed_linux_manifest("0.2.0", 1_000, &key);
    fake.publish("linux-v0.2.0", data, sig);
    let floor = BTreeMap::from([(
        Channel::Stable,
        UpdateRecord {
            version: "0.3.0".into(),
            published_at: date(1_500),
        },
    )]);
    let e = check(&v, "0.1.0", false, &floor, date(2_000), &mut |u| {
        fake.fetch(u)
    })
    .unwrap_err();
    assert_eq!(e, CheckError::Update(UpdateError::StaleManifest));
    assert!(describe(&e).contains("this computer"));
}
