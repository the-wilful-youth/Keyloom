use crate::{Pinned, UpdateError, UpdateVerifier};
use std::io::{Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;

/// Size-capped readers for update transfers: they stop pulling bytes as soon as the cap is exceeded, so an oversized
/// body is never buffered. Generic over the byte source (an HTTP body in the app, fakes in tests).
pub struct UpdateDownload;

const CHUNK: usize = 1 << 16;

impl UpdateDownload {
    /// The whole body, at most `limit` bytes; one byte more fails with `TooLarge` without reading further.
    pub fn collect(bytes: impl Read, limit: i64) -> Result<Vec<u8>, UpdateError> {
        let mut data = Vec::new();
        bytes.take(limit.max(0) as u64 + 1).read_to_end(&mut data)?;
        if data.len() as i64 > limit {
            return Err(UpdateError::TooLarge { limit });
        }
        Ok(data)
    }

    /// Writes at most `limit` bytes into the new file `file` (created exclusively, so an existing file or symlink is
    /// never written through; 0600). `cancelled` is polled at every 64 KiB chunk. Deletes the file on every failure.
    pub(crate) fn write(
        mut bytes: impl Read,
        file: &Path,
        limit: i64,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(), UpdateError> {
        // create_new = O_CREAT|O_EXCL, which never follows a symlink at the final component; std adds O_CLOEXEC.
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(file)?;
        let result = (|| {
            let mut buf = vec![0u8; CHUNK];
            let mut total: i64 = 0;
            loop {
                // Never ask for more than one byte past the cap.
                let want = ((limit - total).max(0) as usize + 1).min(CHUNK);
                let n = match bytes.read(&mut buf[..want]) {
                    Ok(n) => n,
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(e) => return Err(e.into()),
                };
                if n == 0 {
                    break;
                }
                total += n as i64;
                if total > limit {
                    return Err(UpdateError::TooLarge { limit });
                }
                if cancelled() {
                    return Err(UpdateError::Cancelled);
                }
                f.write_all(&buf[..n])?;
            }
            if cancelled() {
                return Err(UpdateError::Cancelled);
            }
            f.sync_all()?;
            Ok(())
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(file);
        }
        result
    }
}

impl UpdateVerifier {
    /// Upper bound for any artifact, whatever a signed manifest declares (a release package is a few MB).
    pub const MAX_ARTIFACT_SIZE: i64 = 256 << 20;

    /// Streams `bytes` into the new file `file` (owner-only), aborting as soon as more than the signed size arrives,
    /// then verifies size and SHA-256 and makes the file read-only (0400). On any failure, cancellation included,
    /// the file is deleted.
    pub fn receive_artifact(
        &self,
        bytes: impl Read,
        file: &Path,
        pin: &impl Pinned,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(), UpdateError> {
        if pin.size() > Self::MAX_ARTIFACT_SIZE {
            return Err(UpdateError::TooLarge {
                limit: Self::MAX_ARTIFACT_SIZE,
            });
        }
        UpdateDownload::write(bytes, file, pin.size(), cancelled)?;
        let finish = self.verify_artifact(file, pin).and_then(|_| {
            Ok(std::fs::set_permissions(
                file,
                std::fs::Permissions::from_mode(0o400),
            )?)
        });
        if finish.is_err() {
            let _ = std::fs::remove_file(file);
        }
        finish
    }
}
