//! Port of macos/Tests/KeyloomUpdateTests/UpdateDownloadTests.swift: caps enforced while reading, temp files
//! owner-only and deleted on every failure. Fake byte sources only; no network.

mod common;

use common::*;
use keyloom_update::*;
use std::cell::Cell;
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::rc::Rc;

/// Serves `data`, then `A` bytes forever if `endless`. Counts the bytes handed out; can raise a cancel flag.
struct Source {
    data: Vec<u8>,
    endless: bool,
    cancel_after: Option<usize>,
    pulled: Rc<Cell<usize>>,
    cancelled: Rc<Cell<bool>>,
}

impl Source {
    fn new(data: &[u8]) -> Self {
        Source {
            data: data.to_vec(),
            endless: false,
            cancel_after: None,
            pulled: Rc::default(),
            cancelled: Rc::default(),
        }
    }
}

impl Read for Source {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let mut n = 0;
        while n < buf.len() {
            let i = self.pulled.get();
            if self.cancel_after == Some(i) {
                self.cancelled.set(true);
            }
            if i >= self.data.len() && !self.endless {
                break;
            }
            buf[n] = self.data.get(i).copied().unwrap_or(0x41);
            self.pulled.set(i + 1);
            n += 1;
        }
        Ok(n)
    }
}

fn artifact() -> Vec<u8> {
    (0..200_000u32).map(|i| i.wrapping_mul(31) as u8).collect()
}

fn verifier() -> UpdateVerifier {
    UpdateVerifier::new(new_key().verifying_key())
}

fn manifest_for(size: i64, sha: &[u8]) -> UpdateManifest {
    let mut m = manifest(
        "1.2.0",
        "https://example.invalid/k.zip",
        sha_hex(sha),
        size,
        1_800_000_000,
    );
    m.minimum_system_version = "14.0".into();
    m
}

fn contents(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect()
}

const NEVER: &dyn Fn() -> bool = &|| false;

#[test]
fn success_leaves_exactly_the_verified_read_only_file() {
    let dir = tempfile::tempdir().unwrap();
    let a = artifact();
    let file = dir.path().join("Keyloom-1.2.0.zip");
    verifier()
        .receive_artifact(
            Source::new(&a),
            &file,
            &manifest_for(a.len() as i64, &a),
            NEVER,
        )
        .unwrap();
    assert_eq!(contents(dir.path()), ["Keyloom-1.2.0.zip"]);
    assert_eq!(std::fs::read(&file).unwrap(), a);
    assert_eq!(
        std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
        0o400
    );
}

#[test]
fn oversized_stream_is_aborted_at_the_signed_size() {
    let dir = tempfile::tempdir().unwrap();
    let a = artifact();
    let mut source = Source::new(&a);
    source.endless = true; // a server that never stops sending
    let pulled = source.pulled.clone();
    let r = verifier().receive_artifact(
        source,
        &dir.path().join("a.zip"),
        &manifest_for(a.len() as i64, &a),
        NEVER,
    );
    assert_eq!(
        r,
        Err(UpdateError::TooLarge {
            limit: a.len() as i64
        })
    );
    assert!(pulled.get() <= a.len() + 1); // stopped at the first byte past the cap
    assert!(contents(dir.path()).is_empty());
}

#[test]
fn declared_size_mismatch_and_checksum_mismatch_delete_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let a = artifact();
    let n = a.len() as i64;
    let file = dir.path().join("a.zip");
    let r = verifier().receive_artifact(Source::new(&a), &file, &manifest_for(n + 10, &a), NEVER); // truncated body
    assert_eq!(
        r,
        Err(UpdateError::SizeMismatch {
            expected: n + 10,
            actual: n
        })
    );
    assert!(contents(dir.path()).is_empty());
    let mut tampered = a.clone();
    tampered[7] ^= 0xFF;
    let r = verifier().receive_artifact(Source::new(&tampered), &file, &manifest_for(n, &a), NEVER);
    assert!(matches!(r, Err(UpdateError::HashMismatch { .. })));
    assert!(contents(dir.path()).is_empty());
}

#[test]
fn manifest_above_the_global_cap_is_refused_before_reading() {
    let dir = tempfile::tempdir().unwrap();
    let a = artifact();
    let source = Source::new(&a);
    let pulled = source.pulled.clone();
    let r = verifier().receive_artifact(
        source,
        &dir.path().join("a.zip"),
        &manifest_for(UpdateVerifier::MAX_ARTIFACT_SIZE + 1, &a),
        NEVER,
    );
    assert_eq!(
        r,
        Err(UpdateError::TooLarge {
            limit: UpdateVerifier::MAX_ARTIFACT_SIZE
        })
    );
    assert!(pulled.get() == 0 && contents(dir.path()).is_empty());
}

#[test]
fn cancellation_stops_the_transfer_and_deletes_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let a = artifact();
    let mut source = Source::new(&a);
    source.cancel_after = Some(1000);
    let (pulled, flag) = (source.pulled.clone(), source.cancelled.clone());
    let r = verifier().receive_artifact(
        source,
        &dir.path().join("a.zip"),
        &manifest_for(a.len() as i64, &a),
        &|| flag.get(),
    );
    assert_eq!(r, Err(UpdateError::Cancelled));
    assert!(pulled.get() < a.len()); // stopped at the next chunk boundary, not at the end
    assert!(contents(dir.path()).is_empty());
}

#[test]
fn existing_file_or_symlink_is_never_written_through() {
    let dir = tempfile::tempdir().unwrap();
    let a = artifact();
    let target = dir.path().join("victim");
    std::fs::write(&target, "keep").unwrap();
    let link = dir.path().join("a.zip");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let r = verifier().receive_artifact(
        Source::new(&a),
        &link,
        &manifest_for(a.len() as i64, &a),
        NEVER,
    );
    assert!(matches!(
        r,
        Err(UpdateError::Io(std::io::ErrorKind::AlreadyExists, _))
    ));
    assert_eq!(std::fs::read(&target).unwrap(), b"keep");
}

#[test]
fn manifest_fetch_is_capped_while_streaming() {
    let mut endless = Source::new(b"");
    endless.endless = true;
    let pulled = endless.pulled.clone();
    assert_eq!(
        UpdateDownload::collect(endless, 4096),
        Err(UpdateError::TooLarge { limit: 4096 })
    );
    assert!(pulled.get() <= 4097);
    assert_eq!(
        UpdateDownload::collect(Source::new(b"ok"), 2).unwrap(),
        b"ok"
    );
}

#[test]
fn malformed_signed_manifest_is_rejected() {
    let key = new_key();
    let v = UpdateVerifier::new(key.verifying_key());
    for body in [
        r#"{"version":"1.2.0"}"#,
        "not json",
        r#"{"version":"1.2.0","build":1,"minimumSystemVersion":"14.0","url":"https://x.invalid/a.zip","sha256":"00","size":1,"releaseNotes":"","publishedAt":"2026-01-01T00:00:00Z"}"#,
    ] {
        let sig = sign(body.as_bytes(), &key);
        assert!(matches!(
            v.verify_manifest(body.as_bytes(), &sig),
            Err(UpdateError::MalformedManifest(_))
        ));
    }
    assert_eq!(
        v.verify_manifest(b"{}", "not base64!"),
        Err(UpdateError::InvalidSignatureEncoding)
    );
}
