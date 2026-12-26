//! Moving encrypted files between devices: the `SyncTransport` trait and the folder implementation (port of
//! `FolderTransport.swift`). Linux watches with inotify where macOS uses vnode dispatch sources.

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rustix::fs::{Mode, OFlags};

use crate::error::{SyncError, SyncLimits, is_valid_sync_device_id};
use crate::password::SyncKeyFileStorage;

/// Called when the sync location changed. May fire in bursts; callers coalesce.
pub type ChangeHandler = Box<dyn Fn() + Send + Sync + 'static>;

/// Moves opaque, already-encrypted files between devices. Implementations never see plaintext.
pub trait SyncTransport: Send + Sync {
    fn device_ids(&self) -> Result<Vec<String>, SyncError>;
    fn read_manifest(&self, device_id: &str) -> Result<Option<Vec<u8>>, SyncError>;
    fn write_manifest(&self, data: &[u8], device_id: &str) -> Result<(), SyncError>;
    /// Complete bundle files only (temp and provider conflict copies are skipped), any order.
    fn bundle_sequences(&self, device_id: &str) -> Result<Vec<i64>, SyncError>;
    fn read_bundle(&self, device_id: &str, sequence: i64) -> Result<Option<Vec<u8>>, SyncError>;
    fn write_bundle(&self, data: &[u8], device_id: &str, sequence: i64) -> Result<(), SyncError>;
    /// Event-driven (no polling). `on_change` may fire in bursts, on a background thread; callers coalesce.
    fn start_watching(&self, on_change: ChangeHandler) -> Result<(), SyncError>;
    fn stop_watching(&self);
    /// The key file next to the synced files, when this transport has one (Swift: `transport as? SyncKeyFileStorage`).
    fn key_file_storage(&self) -> Option<&dyn SyncKeyFileStorage> {
        None
    }
}

/// A user-chosen folder (Syncthing, Dropbox, Nextcloud, a USB disk…; Keyloom depends on none of them):
///
/// ```text
/// <folder>/keyloom-sync/v1/devices/<deviceID>/manifest.klsm
/// <folder>/keyloom-sync/v1/devices/<deviceID>/bundles/<sequence>.klsb
/// <folder>/keyloom-sync/v1/sync-key        (the group's key, locked with the sync password)
/// ```
///
/// Each device writes only its own folder, with temp file + rename. The live SQLite database is never placed here.
/// Files in the folder are hostile (threat model D-SY-9): no symlinks are followed, only bounded regular files are read.
pub struct FolderTransport {
    url: PathBuf,
    max_file_bytes: usize,
    watcher: Mutex<Option<watch::Watcher>>,
}

impl FolderTransport {
    pub fn new(url: impl Into<PathBuf>) -> Self {
        Self::with_max_file_bytes(url, SyncLimits::default().max_envelope_bytes)
    }

    pub fn with_max_file_bytes(url: impl Into<PathBuf>, max_file_bytes: usize) -> Self {
        FolderTransport {
            url: url.into(),
            max_file_bytes,
            watcher: Mutex::new(None),
        }
    }

    pub fn url(&self) -> &Path {
        &self.url
    }

    pub fn max_file_bytes(&self) -> usize {
        self.max_file_bytes
    }

    pub fn root_url(&self) -> PathBuf {
        self.url.join("keyloom-sync/v1")
    }

    fn devices_url(&self) -> PathBuf {
        self.root_url().join("devices")
    }

    fn device_url(&self, id: &str) -> Result<PathBuf, SyncError> {
        if !is_valid_sync_device_id(id) {
            return Err(SyncError::InvalidDeviceId(id.to_string()));
        }
        Ok(self.devices_url().join(id))
    }

    fn bundle_url(&self, id: &str, seq: i64) -> Result<PathBuf, SyncError> {
        Ok(self.device_url(id)?.join(format!("bundles/{seq}.klsb")))
    }

    // MARK: Files

    /// Every existing component between the chosen folder and `dir` must be a real directory (the chosen folder
    /// itself may be a link).
    fn require_real_directories(&self, dir: &Path) -> Result<(), SyncError> {
        let rest = dir
            .strip_prefix(&self.url)
            .map_err(|_| SyncError::Transport("path outside the sync folder".into()))?;
        let mut path = self.url.clone();
        for component in rest.components() {
            path.push(component);
            match std::fs::symlink_metadata(&path) {
                Err(_) => return Ok(()), // missing from here down: nothing to follow
                Ok(m) if m.is_dir() => {}
                Ok(_) => {
                    return Err(SyncError::Transport(format!(
                        "{} is not a folder",
                        path.display()
                    )));
                }
            }
        }
        Ok(())
    }

    fn read(&self, file: &Path) -> Result<Option<Vec<u8>>, SyncError> {
        let dir = file.parent().unwrap_or(&self.url);
        self.require_real_directories(dir)?;
        let name = file
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        // O_NONBLOCK: opening a planted FIFO must not wait for a writer.
        let fd = match rustix::fs::open(
            file,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        ) {
            Ok(fd) => fd,
            Err(rustix::io::Errno::NOENT) => return Ok(None),
            Err(rustix::io::Errno::LOOP) => {
                return Err(SyncError::Transport(format!("{name} is a symbolic link")));
            }
            Err(e) => return Err(SyncError::Transport(errno_text(e))),
        };
        let handle = File::from(fd);
        let meta = handle
            .metadata()
            .map_err(|e| SyncError::Transport(e.to_string()))?;
        if !meta.file_type().is_file() {
            return Err(SyncError::Transport(format!(
                "{name} is not a regular file"
            )));
        }
        if meta.len() > self.max_file_bytes as u64 {
            return Err(SyncError::Oversize);
        }
        let mut data = Vec::new();
        handle
            .take(self.max_file_bytes as u64 + 1)
            .read_to_end(&mut data)
            .map_err(|e| SyncError::Transport(e.to_string()))?;
        if data.len() > self.max_file_bytes {
            return Err(SyncError::Oversize); // grew after fstat
        }
        Ok(Some(data))
    }

    /// Hidden temp file in the destination directory, then rename(2), so readers see the old or the new file, never half.
    fn write(&self, data: &[u8], file: &Path) -> Result<(), SyncError> {
        let dir = file.parent().unwrap_or(&self.url);
        let name = file
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let temp = dir.join(format!(
            ".{name}.{}.tmp",
            uuid::Uuid::new_v4().to_string().to_uppercase()
        ));
        let result = (|| {
            // Else create_dir_all and the write would land wherever a link points.
            self.require_real_directories(dir)?;
            let t = |e: std::io::Error| SyncError::Transport(e.to_string());
            std::fs::create_dir_all(dir).map_err(t)?;
            let fd = rustix::fs::open(
                &temp,
                OFlags::CREATE | OFlags::EXCL | OFlags::WRONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::from_raw_mode(0o644),
            )
            .map_err(|e| SyncError::Transport(errno_text(e)))?;
            std::io::Write::write_all(&mut File::from(fd), data).map_err(t)?;
            std::fs::rename(&temp, file).map_err(t)
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&temp);
        }
        result
    }
}

fn errno_text(e: rustix::io::Errno) -> String {
    std::io::Error::from_raw_os_error(e.raw_os_error()).to_string()
}

/// lstat: a symlink is never a directory.
fn is_directory(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

fn list(dir: &Path) -> Result<Vec<String>, SyncError> {
    if !is_directory(dir) {
        return Ok(Vec::new());
    }
    let entries = std::fs::read_dir(dir).map_err(|e| SyncError::Transport(e.to_string()))?;
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| SyncError::Transport(e.to_string()))?;
        // Names that aren't UTF-8 can't be device ids or bundle names.
        if let Ok(name) = entry.file_name().into_string() {
            names.push(name);
        }
    }
    Ok(names)
}

fn device_ids_in(devices: &Path) -> Result<Vec<String>, SyncError> {
    Ok(list(devices)?
        .into_iter()
        .filter(|id| is_valid_sync_device_id(id) && is_directory(&devices.join(id)))
        .collect())
}

/// Strict "<positive integer>.klsb": skips ".x.tmp", "5 2.klsb", "5 (conflicted copy).klsb", "05.klsb".
fn bundle_sequence(name: &str) -> Option<i64> {
    let digits = name.strip_suffix(".klsb")?;
    if !(1..=18).contains(&digits.len())
        || digits.starts_with('0')
        || !digits.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    digits.parse().ok()
}

impl SyncTransport for FolderTransport {
    fn device_ids(&self) -> Result<Vec<String>, SyncError> {
        device_ids_in(&self.devices_url())
    }

    fn read_manifest(&self, device_id: &str) -> Result<Option<Vec<u8>>, SyncError> {
        self.read(&self.device_url(device_id)?.join("manifest.klsm"))
    }

    fn write_manifest(&self, data: &[u8], device_id: &str) -> Result<(), SyncError> {
        self.write(data, &self.device_url(device_id)?.join("manifest.klsm"))
    }

    fn bundle_sequences(&self, device_id: &str) -> Result<Vec<i64>, SyncError> {
        Ok(list(&self.device_url(device_id)?.join("bundles"))?
            .iter()
            .filter_map(|n| bundle_sequence(n))
            .collect())
    }

    fn read_bundle(&self, device_id: &str, sequence: i64) -> Result<Option<Vec<u8>>, SyncError> {
        self.read(&self.bundle_url(device_id, sequence)?)
    }

    fn write_bundle(&self, data: &[u8], device_id: &str, sequence: i64) -> Result<(), SyncError> {
        self.write(data, &self.bundle_url(device_id, sequence)?)
    }

    /// inotify watches on the chosen folder, the sync tree, every device folder and its bundles folder. Any event
    /// re-scans which directories exist (re-arming after rename/delete) and calls `on_change` on a private thread.
    fn start_watching(&self, on_change: ChangeHandler) -> Result<(), SyncError> {
        let devices = self.devices_url();
        self.require_real_directories(&devices)?;
        std::fs::create_dir_all(&devices).map_err(|e| SyncError::Transport(e.to_string()))?;
        self.stop_watching();
        let watcher = watch::Watcher::start(self.url.clone(), on_change)?;
        *self.watcher.lock().unwrap_or_else(|p| p.into_inner()) = Some(watcher);
        Ok(())
    }

    fn stop_watching(&self) {
        let w = self
            .watcher
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take();
        if let Some(w) = w {
            w.stop();
        }
    }

    fn key_file_storage(&self) -> Option<&dyn SyncKeyFileStorage> {
        Some(self)
    }
}

impl SyncKeyFileStorage for FolderTransport {
    fn read_key_file(&self) -> Result<Option<Vec<u8>>, SyncError> {
        self.read(&self.root_url().join("sync-key"))
    }

    fn write_key_file(&self, data: &[u8]) -> Result<(), SyncError> {
        self.write(data, &self.root_url().join("sync-key"))
    }
}

impl Drop for FolderTransport {
    fn drop(&mut self) {
        self.stop_watching();
    }
}

/// The directories to watch, in the order macOS arms them.
fn wanted_directories(url: &Path) -> Vec<PathBuf> {
    let root = url.join("keyloom-sync/v1");
    let devices = root.join("devices");
    let mut wanted = vec![
        url.to_path_buf(),
        url.join("keyloom-sync"),
        root,
        devices.clone(),
    ];
    for id in device_ids_in(&devices).unwrap_or_default() {
        let dir = devices.join(&id);
        wanted.push(dir.join("bundles"));
        wanted.push(dir);
    }
    wanted
}

#[cfg(target_os = "linux")]
mod watch {
    use std::collections::HashMap;
    use std::mem::MaybeUninit;
    use std::os::fd::{AsFd, OwnedFd};
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::thread::{self, JoinHandle, ThreadId};

    use rustix::event::{EventfdFlags, PollFd, PollFlags};
    use rustix::fs::inotify::{self, CreateFlags, ReadFlags, WatchFlags};

    use super::{ChangeHandler, wanted_directories};
    use crate::error::SyncError;

    pub(super) struct Watcher {
        stop: Arc<OwnedFd>,
        thread: Option<JoinHandle<()>>,
        thread_id: ThreadId,
    }

    impl Watcher {
        pub(super) fn start(url: PathBuf, on_change: ChangeHandler) -> Result<Self, SyncError> {
            let t = |e: rustix::io::Errno| SyncError::Transport(super::errno_text(e));
            let ino = inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK).map_err(t)?;
            let stop = Arc::new(
                rustix::event::eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)
                    .map_err(t)?,
            );
            // Armed before returning, so nothing written after start_watching is missed.
            let mut watches = HashMap::new();
            rearm(&url, &ino, &mut watches);
            let stop_rx = Arc::clone(&stop);
            let thread = thread::Builder::new()
                .name("keyloom-sync-watch".into())
                .spawn(move || run(url, ino, watches, stop_rx, on_change))
                .map_err(|e| SyncError::Transport(e.to_string()))?;
            Ok(Watcher {
                stop,
                thread_id: thread.thread().id(),
                thread: Some(thread),
            })
        }

        /// Ends the thread; joins it unless called from the handler itself (that would wait for itself).
        pub(super) fn stop(mut self) {
            let _ = rustix::io::write(&*self.stop, &1u64.to_ne_bytes());
            if let Some(handle) = self.thread.take() {
                if thread::current().id() != self.thread_id {
                    let _ = handle.join();
                }
            }
        }
    }

    impl Drop for Watcher {
        fn drop(&mut self) {
            if self.thread.is_some() {
                let _ = rustix::io::write(&*self.stop, &1u64.to_ne_bytes());
            }
        }
    }

    fn rearm(url: &PathBuf, ino: &OwnedFd, watches: &mut HashMap<PathBuf, i32>) {
        let wanted = wanted_directories(url);
        watches.retain(|path, wd| {
            let keep = wanted.contains(path);
            if !keep {
                let _ = inotify::remove_watch(ino, *wd);
            }
            keep
        });
        let mask = WatchFlags::CREATE
            | WatchFlags::DELETE
            | WatchFlags::MOVED_FROM
            | WatchFlags::MOVED_TO
            | WatchFlags::CLOSE_WRITE
            | WatchFlags::DELETE_SELF
            | WatchFlags::MOVE_SELF
            | WatchFlags::ONLYDIR;
        for path in wanted {
            if watches.contains_key(&path) {
                continue;
            }
            // The chosen folder itself may be a link; nothing below it is followed.
            let flags = if &path == url {
                mask
            } else {
                mask | WatchFlags::DONT_FOLLOW
            };
            // Missing: its parent's watch will notice it appearing.
            if let Ok(wd) = inotify::add_watch(ino, &path, flags) {
                watches.insert(path, wd);
            }
        }
    }

    fn run(
        url: PathBuf,
        ino: OwnedFd,
        mut watches: HashMap<PathBuf, i32>,
        stop: Arc<OwnedFd>,
        on_change: ChangeHandler,
    ) {
        let mut buf = [MaybeUninit::<u8>::uninit(); 8192];
        loop {
            let mut fds = [
                PollFd::new(&ino, PollFlags::IN),
                PollFd::new(&*stop, PollFlags::IN),
            ];
            match rustix::event::poll(&mut fds, None) {
                Ok(_) => {}
                Err(rustix::io::Errno::INTR) => continue,
                Err(_) => return,
            }
            if !fds[1].revents().is_empty() {
                return;
            }
            let mut gone = Vec::new();
            let mut any = false;
            let mut reader = inotify::Reader::new(ino.as_fd(), &mut buf);
            loop {
                match reader.next() {
                    Ok(event) => {
                        any = true;
                        if event.events().intersects(
                            ReadFlags::IGNORED | ReadFlags::DELETE_SELF | ReadFlags::MOVE_SELF,
                        ) {
                            gone.push(event.wd());
                        }
                    }
                    Err(rustix::io::Errno::INTR) => continue,
                    Err(_) => break, // AGAIN: drained
                }
            }
            if !any {
                continue;
            }
            for wd in gone {
                watches.retain(|_, w| {
                    let keep = *w != wd;
                    if !keep {
                        let _ = inotify::remove_watch(&ino, wd);
                    }
                    keep
                });
            }
            rearm(&url, &ino, &mut watches);
            on_change();
        }
    }
}

/// Folder watching is implemented with inotify; other systems (only used for native `cargo test` on a Mac) can't watch.
#[cfg(not(target_os = "linux"))]
mod watch {
    use std::path::PathBuf;

    use super::ChangeHandler;
    use crate::error::SyncError;

    pub(super) struct Watcher;

    impl Watcher {
        pub(super) fn start(_url: PathBuf, _on_change: ChangeHandler) -> Result<Self, SyncError> {
            let _ = super::wanted_directories;
            Err(SyncError::Transport(
                "watching a sync folder is supported on Linux only".into(),
            ))
        }

        pub(super) fn stop(self) {}
    }
}

#[cfg(test)]
mod tests {
    use super::bundle_sequence;

    #[test]
    fn bundle_names_are_strict() {
        assert_eq!(bundle_sequence("7.klsb"), Some(7));
        assert_eq!(
            bundle_sequence("999999999999999999.klsb"),
            Some(999_999_999_999_999_999)
        );
        for bad in [
            "0.klsb",
            "07.klsb",
            ".7.klsb.tmp",
            "5 2.klsb",
            "5 (conflicted copy).klsb",
            "1234567890123456789.klsb",
            ".klsb",
            "７.klsb",
            "7.klsb.icloud",
        ] {
            assert_eq!(bundle_sequence(bad), None, "{bad}");
        }
    }
}
