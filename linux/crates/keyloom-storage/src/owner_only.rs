//! Owner-only file creation for anything holding snippet data (database, backups, exports): files are created 0600
//! from the first byte with `O_NOFOLLOW`, never chmod-ed afterwards by path (port of `OwnerOnlyFile.swift`).

use rustix::fs::{Mode, OFlags};
use std::fmt;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure(pub String);

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Failure {}

fn errno(e: rustix::io::Errno) -> i32 {
    e.raw_os_error()
}

fn io_errno(e: &std::io::Error) -> i32 {
    e.raw_os_error().unwrap_or(0)
}

pub struct OwnerOnlyFile;

impl OwnerOnlyFile {
    /// Writes `data` to `path` atomically: a 0600 temp file in the same directory (O_CREAT|O_EXCL|O_NOFOLLOW), fsync,
    /// then rename over `path` (a symlink at `path` is replaced, not followed).
    pub fn write(data: &[u8], path: &Path) -> Result<(), Failure> {
        let temp = Self::create_temp(path)?;
        let result = (|| {
            let fd = rustix::fs::open(
                &temp,
                OFlags::WRONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::empty(),
            )
            .map_err(|e| {
                Failure(format!(
                    "cannot open {}: errno {}",
                    temp.display(),
                    errno(e)
                ))
            })?;
            let mut file = File::from(fd);
            file.write_all(data).map_err(|e| {
                Failure(format!(
                    "cannot write {}: errno {}",
                    temp.display(),
                    io_errno(&e)
                ))
            })?;
            file.sync_all().map_err(|e| {
                Failure(format!(
                    "cannot sync {}: errno {}",
                    temp.display(),
                    io_errno(&e)
                ))
            })?;
            std::fs::rename(&temp, path).map_err(|e| {
                Failure(format!(
                    "cannot replace {}: errno {}",
                    path.display(),
                    io_errno(&e)
                ))
            })
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&temp);
        }
        result
    }

    /// Reads a regular file without following a symlink (or blocking on a FIFO), refusing anything over `max` bytes.
    /// None when it doesn't exist. For small owner-only files: sync settings, the secrets fallback.
    pub fn read(path: &Path, max: u64) -> io::Result<Option<Vec<u8>>> {
        let fd = match rustix::fs::open(
            path,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        ) {
            Ok(fd) => fd,
            Err(rustix::io::Errno::NOENT) => return Ok(None),
            Err(e) => return Err(io::Error::from_raw_os_error(e.raw_os_error())),
        };
        let file = File::from(fd);
        let meta = file.metadata()?;
        if !meta.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "not a regular file",
            ));
        }
        let too_large = || io::Error::new(io::ErrorKind::InvalidData, "file too large");
        if meta.len() > max {
            return Err(too_large());
        }
        // Bounded even if the file grows between fstat and read.
        let mut out = Vec::new();
        file.take(max.saturating_add(1)).read_to_end(&mut out)?;
        if out.len() as u64 > max {
            return Err(too_large());
        }
        Ok(Some(out))
    }

    /// A new empty 0600 file next to `target` (same file system, so link/rename onto `target` are atomic).
    pub fn create_temp(target: &Path) -> Result<PathBuf, Failure> {
        let name = target
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let dir = target.parent().unwrap_or(Path::new("/"));
        let temp = dir.join(format!(
            ".{name}.{}.tmp",
            crate::uuid_string(&Uuid::new_v4())
        ));
        rustix::fs::open(
            &temp,
            OFlags::CREATE | OFlags::EXCL | OFlags::WRONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::from_raw_mode(0o600),
        )
        .map_err(|e| {
            Failure(format!(
                "cannot create {}: errno {}",
                temp.display(),
                errno(e)
            ))
        })?;
        Ok(temp)
    }

    /// Opens or creates `path` 0600 without following a symlink and checks it is a regular file owned by this user.
    pub fn create_if_needed(path: &Path) -> Result<(), Failure> {
        let fd = rustix::fs::open(
            path,
            OFlags::CREATE | OFlags::RDWR | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::from_raw_mode(0o600),
        )
        .map_err(|e| {
            Failure(format!(
                "cannot open {}: errno {}",
                path.display(),
                errno(e)
            ))
        })?;
        let st = rustix::fs::fstat(&fd).map_err(|_| {
            Failure(format!(
                "{} is not a regular file owned by you",
                path.display()
            ))
        })?;
        let regular = rustix::fs::FileType::from_raw_mode(st.st_mode as _)
            == rustix::fs::FileType::RegularFile;
        if !regular || st.st_uid != rustix::process::getuid().as_raw() {
            return Err(Failure(format!(
                "{} is not a regular file owned by you",
                path.display()
            )));
        }
        if st.st_mode as u32 & 0o077 != 0 {
            let _ = rustix::fs::fchmod(&fd, Mode::from_raw_mode(0o600));
        }
        Ok(())
    }

    /// Requires `dir` to be a directory owned by this user with no group/other access; tightens it to 0700 if we own it.
    pub fn ensure_private_directory(dir: &Path) -> Result<(), Failure> {
        let st = match std::fs::symlink_metadata(dir) {
            Ok(m) if m.is_dir() => m,
            _ => return Err(Failure(format!("{} is not a directory", dir.display()))),
        };
        if st.uid() != rustix::process::getuid().as_raw() {
            return Err(Failure(format!(
                "{} is not owned by you; refusing to keep data there",
                dir.display()
            )));
        }
        if st.mode() & 0o077 != 0 {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).map_err(|e| {
                Failure(format!(
                    "cannot make {} private (0700): errno {}",
                    dir.display(),
                    io_errno(&e)
                ))
            })?;
        }
        Ok(())
    }
}

/// Creates `dir` and missing parents with mode 0700 (Foundation's `createDirectory(…, attributes: 0700)`).
pub fn create_private_dirs(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
}
