//! Ports of UpdateChannelTests, UpdateCheckerSecurityTests, UpdateCheckerVersionTests and UpdateAutomaticCheckTests
//! for the Linux checker (`linux-v…` tags, package artifacts). A fake fetcher serves the GitHub API pages and assets;
//! no real network.

use std::cell::RefCell;
use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use chrono::{DateTime, Utc};
use ed25519_dalek::{Signer, SigningKey};
use keyloom_appmodel::update_checker::{Fetcher, UpdateChecker, UpdatePreferences, UpdateState};
use keyloom_update::{Arch, PackageFormat, ReleaseError};
use sha2::{Digest, Sha256};
use tempfile::TempDir;
use url::Url;

const WAIT: Duration = Duration::from_secs(30);
const PACKAGE: &[u8] = b"package bytes";

fn key() -> SigningKey {
    SigningKey::from_bytes(&[7; 32])
}

fn key_file(k: &SigningKey) -> String {
    format!("# comment\n{}\n", B64.encode(k.verifying_key().to_bytes()))
}

fn date(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
}

fn sha_hex(d: &[u8]) -> String {
    Sha256::digest(d)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// A signed manifest with deb and tarball artifacts (no rpm) for both architectures.
fn signed_with(
    version: &str,
    published: &str,
    expires: Option<&str>,
    signer: &SigningKey,
) -> (Vec<u8>, Vec<u8>) {
    let hash = sha_hex(PACKAGE);
    let n = PACKAGE.len();
    let artifact = |format: &str, arch: &str| {
        format!(
            r#"{{"format":"{format}","arch":"{arch}","url":"https://github.com/the-wilful-youth/Keyloom/releases/download/linux-v{version}/k-{arch}.{format}","sha256":"{hash}","size":{n}}}"#
        )
    };
    let artifacts = ["deb", "tar.gz"]
        .iter()
        .flat_map(|f| ["x86_64", "aarch64"].map(|a| artifact(f, a)))
        .collect::<Vec<_>>()
        .join(",");
    let expires = expires
        .map(|e| format!(r#","expiresAt":"{e}""#))
        .unwrap_or_default();
    let m = format!(
        r#"{{"version":"{version}","build":1,"minimumSystemVersion":"0","url":"https://example.com/../x.tar.gz","sha256":"{hash}","size":{n},"releaseNotes":"Notes {version}","publishedAt":"{published}"{expires},"artifacts":[{artifacts}]}}"#
    )
    .into_bytes();
    let sig = B64.encode(signer.sign(&m).to_bytes()).into_bytes();
    (m, sig)
}

fn signed(version: &str) -> (Vec<u8>, Vec<u8>) {
    signed_with(version, "2026-12-01T00:00:00Z", None, &key())
}

/// One release in the fake API. None manifest/signature: that asset is missing.
#[derive(Clone)]
struct FakeRelease {
    tag: String,
    prerelease: bool,
    draft: bool,
    manifest: Option<Vec<u8>>,
    signature: Option<Vec<u8>>,
    host: String,
}

/// A complete release (signed manifest whose version equals the tag); prerelease flag from the version.
fn release(version: &str) -> FakeRelease {
    let (m, s) = signed(version);
    FakeRelease {
        tag: format!("linux-v{version}"),
        prerelease: version.contains('-'),
        draft: false,
        manifest: Some(m),
        signature: Some(s),
        host: "github.com".into(),
    }
}

/// Serves `releases` (newest first) as API pages of PER_PAGE, and their assets by URL.
fn fake_github(releases: Vec<FakeRelease>, requested: Arc<Mutex<Vec<Url>>>) -> Fetcher {
    let mut assets: HashMap<String, Vec<u8>> = HashMap::new();
    let json: Vec<serde_json::Value> = releases
        .iter()
        .map(|r| {
            let mut list = Vec::new();
            for (name, data) in [("manifest.json", &r.manifest), ("manifest.json.sig", &r.signature)] {
                let Some(data) = data else { continue };
                let url = format!("https://{}/the-wilful-youth/Keyloom/releases/download/{}/{name}", r.host, r.tag);
                assets.insert(url.clone(), data.clone());
                list.push(serde_json::json!({"name": name, "browser_download_url": url, "size": data.len()}));
            }
            serde_json::json!({"tag_name": r.tag, "draft": r.draft, "prerelease": r.prerelease, "assets": list, "body": "notes"})
        })
        .collect();
    let per = keyloom_update::PER_PAGE;
    let pages: Vec<Vec<u8>> = json
        .chunks(per)
        .map(|c| serde_json::to_vec(c).unwrap())
        .collect();
    Arc::new(move |url: &Url| {
        requested.lock().unwrap().push(url.clone());
        if url.host_str() == Some("api.github.com") {
            let page: usize = url
                .query_pairs()
                .find(|(k, _)| k == "page")
                .and_then(|(_, v)| v.parse().ok())
                .unwrap_or(1);
            return Ok(pages
                .get(page - 1)
                .cloned()
                .unwrap_or_else(|| b"[]".to_vec()));
        }
        assets
            .get(url.as_str())
            .cloned()
            .ok_or(ReleaseError::Http(404))
    })
}

fn github(releases: Vec<FakeRelease>) -> Fetcher {
    fake_github(releases, Arc::new(Mutex::new(Vec::new())))
}

struct Env {
    _dir: TempDir,
    prefs: PathBuf,
}

fn env() -> Env {
    let dir = tempfile::tempdir().unwrap();
    let prefs = dir.path().join("updates.json");
    Env { _dir: dir, prefs }
}

fn checker_at(e: &Env, running: &str, fetch: Fetcher, now: DateTime<Utc>) -> UpdateChecker {
    UpdateChecker::new(
        Some(key_file(&key())),
        running,
        PackageFormat::Deb,
        e.prefs.clone(),
    )
    .with_arch(Arch::X86_64)
    .with_clock(move || now)
    .with_fetcher(fetch)
    .with_downloader(Arc::new(|_| {
        let f = std::env::temp_dir().join(format!("dl-{}", uuid::Uuid::new_v4()));
        std::fs::write(&f, PACKAGE).unwrap();
        Ok(f)
    }))
}

fn checker(e: &Env, running: &str, fetch: Fetcher) -> UpdateChecker {
    checker_at(e, running, fetch, date("2026-12-02T00:00:00Z"))
}

fn set_prereleases(e: &Env, on: bool) {
    let mut p = UpdatePreferences::load(&e.prefs);
    p.include_prereleases = Some(on);
    p.save(&e.prefs).unwrap();
}

fn check_with(running: &str, opt_in: Option<bool>, fetch: Fetcher) -> UpdateState {
    let e = env();
    if let Some(on) = opt_in {
        set_prereleases(&e, on);
    }
    let mut u = checker(&e, running, fetch);
    u.check();
    assert!(u.wait_until_idle(WAIT));
    u.state().clone()
}

fn available(v: &str) -> UpdateState {
    UpdateState::Available {
        version: v.into(),
        notes: format!("Notes {v}"),
    }
}

fn failure(s: &UpdateState) -> String {
    match s {
        UpdateState::Failed(m) => m.clone(),
        other => panic!("expected a failure, got {other:?}"),
    }
}

// MARK: channels (UpdateChannelTests)

#[test]
fn stable_build_ignores_prereleases() {
    let api = || {
        github(vec![
            release("1.2.0-beta.1"),
            release("1.1.0"),
            release("1.0.0"),
        ])
    };
    assert_eq!(check_with("1.0.0", None, api()), available("1.1.0"));
    assert_eq!(
        check_with("1.1.0", None, api()),
        UpdateState::UpToDate("1.1.0".into())
    );
    assert_eq!(
        check_with("1.1.0", Some(true), api()),
        available("1.2.0-beta.1")
    );
    // A SemVer-prerelease tag not flagged as pre-release still isn't offered to stable builds.
    let mut unflagged = release("1.3.0-rc.1");
    unflagged.prerelease = false;
    assert_eq!(
        check_with("1.1.0", None, github(vec![unflagged, release("1.1.0")])),
        UpdateState::UpToDate("1.1.0".into())
    );
}

#[test]
fn beta_build_picks_the_newest_prerelease() {
    let api = || {
        github(vec![
            release("1.0.0-beta.1"),
            release("1.0.0-beta.3"),
            release("1.0.0-beta.2"),
            release("0.9.0"),
        ])
    };
    assert_eq!(
        check_with("1.0.0-beta.1", None, api()),
        available("1.0.0-beta.3")
    );
    assert_eq!(
        check_with("1.0.0-beta.1", Some(false), api()),
        UpdateState::UpToDate("1.0.0-beta.1".into())
    );
}

#[test]
fn prerelease_ordering_follows_semver() {
    for (older, newer) in [
        ("1.0.0-beta.1", "1.0.0-beta.2"),
        ("1.0.0-beta.9", "1.0.0-rc.1"),
        ("1.0.0-rc.1", "1.0.0"),
        ("1.0.0-beta.2", "1.0.0-beta.10"),
    ] {
        for list in [
            vec![release(older), release(newer)],
            vec![release(newer), release(older)],
        ] {
            assert_eq!(
                check_with("0.9.0-beta.1", None, github(list)),
                available(newer),
                "{older} < {newer}"
            );
        }
    }
}

#[test]
fn beta_is_promoted_to_the_stable_release() {
    let api = github(vec![
        release("1.0.0"),
        release("1.0.0-beta.2"),
        release("1.0.0-beta.1"),
    ]);
    assert_eq!(check_with("1.0.0-beta.2", None, api), available("1.0.0"));
}

#[test]
fn downgrade_or_equal_is_not_offered() {
    let api = || github(vec![release("1.0.0"), release("0.9.0")]);
    assert_eq!(
        check_with("1.0.0", None, api()),
        UpdateState::UpToDate("1.0.0".into())
    );
    assert_eq!(
        check_with("1.1.0", None, api()),
        UpdateState::UpToDate("1.1.0".into())
    );
    assert_eq!(
        check_with("1.0.0", None, github(Vec::new())),
        UpdateState::UpToDate("1.0.0".into())
    );
}

#[test]
fn drafts_and_mac_releases_are_ignored() {
    let mut draft = release("2.0.0");
    draft.draft = true;
    let mut mac = release("3.0.0");
    mac.tag = "v3.0.0".into(); // the Mac's tag scheme: never considered on Linux
    let api = github(vec![draft, mac, release("1.1.0")]);
    assert_eq!(check_with("1.0.0", Some(true), api), available("1.1.0"));
}

#[test]
fn pagination_finds_a_stable_release_on_a_later_page_and_stays_bounded() {
    let per = keyloom_update::PER_PAGE;
    let mut list: Vec<FakeRelease> = (1..=per)
        .map(|i| release(&format!("1.0.0-beta.{i}")))
        .collect();
    list.push(release("1.0.0"));
    assert_eq!(
        check_with("1.0.0-beta.1", None, github(list)),
        available("1.0.0")
    );

    let seen = Arc::new(Mutex::new(Vec::new()));
    let many: Vec<FakeRelease> = (1..=per * 7)
        .map(|i| FakeRelease {
            manifest: None,
            signature: None,
            ..release(&format!("0.0.{i}"))
        })
        .collect();
    check_with("1.0.0", None, fake_github(many, seen.clone()));
    let api_calls = seen
        .lock()
        .unwrap()
        .iter()
        .filter(|u| u.host_str() == Some("api.github.com"))
        .count();
    assert_eq!(api_calls, keyloom_update::MAX_PAGES);
}

#[test]
fn missing_manifest_asset_reports_incomplete_instead_of_an_older_release() {
    let mut bare = release("1.2.0");
    bare.signature = None;
    let state = check_with("1.0.0", None, github(vec![bare, release("1.1.0")]));
    assert!(failure(&state).contains("incomplete"), "{state:?}");
}

#[test]
fn manifest_version_must_equal_the_tag() {
    let mut r = release("1.1.0"); // validly signed, but attached to a newer tag
    r.tag = "linux-v1.2.0".into();
    let state = check_with("1.0.0", None, github(vec![r]));
    assert!(failure(&state).contains("doesn't match"), "{state:?}");
}

#[test]
fn invalid_signature_is_rejected() {
    let (m, _) = signed("1.1.0");
    let (_, forged) = signed_with(
        "1.1.0",
        "2026-12-01T00:00:00Z",
        None,
        &SigningKey::from_bytes(&[9; 32]),
    );
    let r = FakeRelease {
        manifest: Some(m),
        signature: Some(forged),
        ..release("1.1.0")
    };
    let state = check_with("1.0.0", None, github(vec![r]));
    assert!(failure(&state).contains("signed"), "{state:?}");
}

#[test]
fn malformed_release_list_is_rejected() {
    for body in [
        "not json",
        "{\"message\":\"Not Found\"}",
        "[{\"tag_name\":1}]",
    ] {
        let state = check_with(
            "1.0.0",
            None,
            Arc::new(move |_: &Url| Ok(body.as_bytes().to_vec())),
        );
        assert!(
            failure(&state).contains("release list"),
            "{body}: {state:?}"
        );
    }
}

#[test]
fn rate_limit_and_http_errors_are_explained() {
    for status in [403, 429] {
        let state = check_with(
            "1.0.0",
            None,
            Arc::new(move |_: &Url| Err(ReleaseError::Http(status))),
        );
        assert!(failure(&state).contains("limit"), "{status}: {state:?}");
    }
    let state = check_with(
        "1.0.0",
        None,
        Arc::new(|_: &Url| Err(ReleaseError::Http(500))),
    );
    assert!(failure(&state).contains("500"));
    let state = check_with(
        "1.0.0",
        None,
        Arc::new(|_: &Url| Err(ReleaseError::Transport("dns".into()))),
    );
    assert!(failure(&state).contains("couldn't be reached"));
}

#[test]
fn asset_host_outside_github_is_rejected() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let mut evil = release("1.1.0");
    evil.host = "example.com".into();
    let state = check_with("1.0.0", None, fake_github(vec![evil], seen.clone()));
    assert!(failure(&state).contains("outside GitHub"), "{state:?}");
    assert!(
        seen.lock()
            .unwrap()
            .iter()
            .all(|u| u.host_str() == Some("api.github.com"))
    );
}

// MARK: security (UpdateCheckerSecurityTests)

fn single(m: (Vec<u8>, Vec<u8>), version: &str) -> Fetcher {
    github(vec![FakeRelease {
        manifest: Some(m.0),
        signature: Some(m.1),
        ..release(version)
    }])
}

#[test]
fn replayed_older_manifest_is_rejected_after_a_newer_one_was_seen() {
    let e = env();
    let now = date("2027-01-01T00:00:00Z");
    let mut fresh = checker_at(
        &e,
        "1.0.0",
        single(
            signed_with("1.2.0", "2026-12-01T00:00:00Z", None, &key()),
            "1.2.0",
        ),
        now,
    );
    fresh.check();
    assert!(fresh.wait_until_idle(WAIT));
    assert_eq!(*fresh.state(), available("1.2.0"));
    // Later, an attacker serves the older (validly signed) 1.1.0 manifest to hide 1.2.0.
    let mut replay = checker_at(
        &e,
        "1.0.0",
        single(
            signed_with("1.1.0", "2026-11-01T00:00:00Z", None, &key()),
            "1.1.0",
        ),
        now,
    );
    replay.check();
    assert!(replay.wait_until_idle(WAIT));
    assert!(failure(replay.state()).contains("older"));
}

#[test]
fn expired_manifest_is_rejected() {
    let e = env();
    let m = signed_with(
        "1.2.0",
        "2026-12-01T00:00:00Z",
        Some("2026-12-31T00:00:00Z"),
        &key(),
    );
    let mut u = checker_at(
        &e,
        "1.0.0",
        single(m, "1.2.0"),
        date("2027-01-01T00:00:00Z"),
    );
    u.check();
    assert!(u.wait_until_idle(WAIT));
    assert!(failure(u.state()).contains("expired"));
}

#[test]
fn prereleases_need_opt_in() {
    let e = env();
    let beta = || single(signed("1.1.0-beta.1"), "1.1.0-beta.1");
    let mut stable = checker(&e, "1.0.0", beta());
    stable.check();
    assert!(stable.wait_until_idle(WAIT));
    assert_eq!(*stable.state(), UpdateState::UpToDate("1.0.0".into()));
    set_prereleases(&e, true);
    let mut opted = checker(&e, "1.0.0", beta());
    opted.check();
    assert!(opted.wait_until_idle(WAIT));
    assert_eq!(*opted.state(), available("1.1.0-beta.1"));
}

#[test]
fn download_is_verified_safely_named_and_read_only() {
    let e = env();
    let mut u = checker(&e, "1.0.0", single(signed("1.2.0"), "1.2.0"));
    u.check();
    assert!(u.wait_until_idle(WAIT));
    u.download();
    assert_eq!(*u.state(), UpdateState::Downloading);
    assert!(u.wait_until_idle(WAIT));
    let UpdateState::Downloaded(file) = u.state().clone() else {
        panic!("no download: {:?}", u.state())
    };
    assert_eq!(file.file_name().unwrap(), "keyloom-1.2.0-x86_64.deb"); // not "x.tar.gz" or ".." from a URL
    assert_eq!(
        std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
        0o400
    );
    assert_eq!(std::fs::read(&file).unwrap(), PACKAGE);
    let dir = file.parent().unwrap();
    assert_eq!(
        std::fs::metadata(dir).unwrap().permissions().mode() & 0o777,
        0o700
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_download_that_doesnt_match_the_checksum_is_deleted() {
    let e = env();
    let mut u =
        checker(&e, "1.0.0", single(signed("1.2.0"), "1.2.0")).with_downloader(Arc::new(|_| {
            let f = std::env::temp_dir().join(format!("dl-{}", uuid::Uuid::new_v4()));
            std::fs::write(&f, b"tampered bytes").unwrap();
            Ok(f)
        }));
    u.check();
    assert!(u.wait_until_idle(WAIT));
    u.download();
    assert!(u.wait_until_idle(WAIT));
    assert!(failure(u.state()).contains("checksum"));
}

#[test]
fn placeholder_key_makes_updates_unverifiable_without_network() {
    let e = env();
    let calls = Arc::new(Mutex::new(Vec::new()));
    let mut u = UpdateChecker::new(
        Some("# comment\nPLACEHOLDER\n".into()),
        "1.0.0",
        PackageFormat::Deb,
        e.prefs.clone(),
    )
    .with_fetcher(fake_github(vec![release("1.2.0")], calls.clone()));
    u.check();
    assert_eq!(*u.state(), UpdateState::Unverifiable);
    assert!(calls.lock().unwrap().is_empty());
    let mut real = checker(&e, "1.0.0", github(vec![release("1.2.0")]));
    real.check();
    assert!(real.wait_until_idle(WAIT));
    assert_eq!(*real.state(), available("1.2.0"));
}

// MARK: versions (UpdateCheckerVersionTests)

#[test]
fn prerelease_build_is_offered_the_next_beta_unless_the_user_opted_out() {
    let api = || single(signed("1.0.0-beta.2"), "1.0.0-beta.2");
    assert_eq!(
        check_with("1.0.0-beta.1", None, api()),
        available("1.0.0-beta.2")
    );
    assert_eq!(
        check_with("1.0.0-beta.1", Some(false), api()),
        UpdateState::UpToDate("1.0.0-beta.1".into())
    );
    assert_eq!(
        check_with("0.9.0", None, api()),
        UpdateState::UpToDate("0.9.0".into())
    );
}

#[test]
fn beta_build_is_offered_the_final_release() {
    let api = || single(signed("1.0.0"), "1.0.0");
    assert_eq!(check_with("1.0.0-beta.1", None, api()), available("1.0.0"));
    assert_eq!(
        check_with("1.0.0", None, api()),
        UpdateState::UpToDate("1.0.0".into())
    );
}

// MARK: Linux artifacts

#[test]
fn a_release_without_a_package_for_this_system_is_unsupported() {
    let e = env();
    let mut u = UpdateChecker::new(
        Some(key_file(&key())),
        "1.0.0",
        PackageFormat::Rpm,
        e.prefs.clone(),
    )
    .with_arch(Arch::X86_64)
    .with_clock(|| date("2026-12-02T00:00:00Z"))
    .with_fetcher(github(vec![release("1.1.0")]));
    u.check();
    assert!(u.wait_until_idle(WAIT));
    let UpdateState::Unsupported { version, reason } = u.state().clone() else {
        panic!("{:?}", u.state())
    };
    assert_eq!(version, "1.1.0");
    assert!(
        reason.contains("rpm") && reason.contains("x86_64"),
        "{reason}"
    );
}

#[test]
fn a_tarball_install_downloads_the_tarball() {
    let e = env();
    let mut u = UpdateChecker::new(
        Some(key_file(&key())),
        "1.0.0",
        PackageFormat::TarGz,
        e.prefs.clone(),
    )
    .with_arch(Arch::Aarch64)
    .with_clock(|| date("2026-12-02T00:00:00Z"))
    .with_fetcher(github(vec![release("1.1.0")]))
    .with_downloader(Arc::new(|_| {
        let f = std::env::temp_dir().join(format!("dl-{}", uuid::Uuid::new_v4()));
        std::fs::write(&f, PACKAGE).unwrap();
        Ok(f)
    }));
    u.check();
    assert!(u.wait_until_idle(WAIT));
    u.download();
    assert!(u.wait_until_idle(WAIT));
    let UpdateState::Downloaded(file) = u.state().clone() else {
        panic!("{:?}", u.state())
    };
    assert_eq!(file.file_name().unwrap(), "keyloom-1.1.0-aarch64.tar.gz");
    std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
}

// MARK: daily check (UpdateAutomaticCheckTests)

struct Clock(Mutex<DateTime<Utc>>);

fn daily(
    e: &Env,
    releases: Vec<FakeRelease>,
    clock: Arc<Clock>,
    requests: Arc<AtomicUsize>,
) -> UpdateChecker {
    let api = github(releases);
    let counted: Fetcher = Arc::new(move |u: &Url| {
        requests.fetch_add(1, Ordering::SeqCst);
        api(u)
    });
    checker(e, "1.2.0", counted).with_clock(move || *clock.0.lock().unwrap())
}

fn due(u: &mut UpdateChecker) -> bool {
    let slot = Rc::new(RefCell::new(None));
    let s = slot.clone();
    u.check_if_due(move |_, ready| *s.borrow_mut() = Some(ready));
    assert!(u.wait_until_idle(WAIT));
    slot.borrow_mut().take().expect("check_if_due finished")
}

#[test]
fn daily_check_downloads_a_found_update_and_then_waits_a_day() {
    let e = env();
    let clock = Arc::new(Clock(Mutex::new(date("2027-01-01T09:00:00Z"))));
    let requests = Arc::new(AtomicUsize::new(0));
    let mut u = daily(&e, vec![release("1.2.1")], clock.clone(), requests.clone());

    assert!(due(&mut u));
    let UpdateState::Downloaded(file) = u.state().clone() else {
        panic!("not downloaded: {:?}", u.state())
    };
    assert_eq!(u.offered(), Some(("1.2.1".into(), "Notes 1.2.1".into())));
    assert!(!due(&mut u)); // a waiting download blocks further checks
    std::fs::remove_dir_all(file.parent().unwrap()).unwrap();

    u.reset();
    let after_first = requests.load(Ordering::SeqCst);
    *clock.0.lock().unwrap() += chrono::Duration::hours(23);
    assert!(!due(&mut u));
    assert_eq!(requests.load(Ordering::SeqCst), after_first); // within a day: no network at all
    *clock.0.lock().unwrap() += chrono::Duration::hours(1);
    assert!(due(&mut u));
    assert!(requests.load(Ordering::SeqCst) > after_first);
    if let UpdateState::Downloaded(f) = u.state() {
        std::fs::remove_dir_all(f.parent().unwrap()).unwrap();
    }
}

#[test]
fn daily_check_is_silent_when_up_to_date_and_off_when_turned_off() {
    let clock = Arc::new(Clock(Mutex::new(date("2027-01-01T09:00:00Z"))));
    let requests = Arc::new(AtomicUsize::new(0));
    let e = env();
    let mut up_to_date = daily(&e, vec![release("1.2.0")], clock.clone(), requests.clone());
    assert!(!due(&mut up_to_date));
    assert_eq!(*up_to_date.state(), UpdateState::Idle);
    assert_eq!(up_to_date.offered(), None);

    let off = env();
    let mut u = daily(&off, vec![release("1.2.1")], clock, requests.clone());
    u.set_automatic_checks(false);
    assert!(!u.automatic_checks());
    let before = requests.load(Ordering::SeqCst);
    assert!(!due(&mut u));
    assert_eq!(requests.load(Ordering::SeqCst), before);
}

#[test]
fn daily_check_runs_again_after_the_clock_was_set_back() {
    let e = env();
    let clock = Arc::new(Clock(Mutex::new(date("2027-01-01T09:00:00Z"))));
    // Recorded under a clock far in the future.
    let p = UpdatePreferences {
        last_check: Some(date("2027-01-31T09:00:00Z")),
        ..UpdatePreferences::default()
    };
    p.save(&e.prefs).unwrap();
    let requests = Arc::new(AtomicUsize::new(0));
    let mut u = daily(&e, vec![release("1.2.0")], clock, requests.clone());
    assert!(!due(&mut u));
    assert!(requests.load(Ordering::SeqCst) > 0);
}

#[test]
fn preferences_are_owner_only_and_survive_a_broken_file() {
    let e = env();
    let mut u = checker(&e, "1.0.0", github(vec![release("1.0.0")]));
    u.check();
    assert!(u.wait_until_idle(WAIT));
    let p = UpdatePreferences::load(&e.prefs);
    assert_eq!(p.last_check, Some(date("2026-12-02T00:00:00Z")));
    assert_eq!(
        std::fs::metadata(&e.prefs).unwrap().permissions().mode() & 0o777,
        0o600
    );
    std::fs::write(&e.prefs, b"not json").unwrap();
    assert_eq!(
        UpdatePreferences::load(&e.prefs),
        UpdatePreferences::default()
    );
    assert!(u.automatic_checks());
}
