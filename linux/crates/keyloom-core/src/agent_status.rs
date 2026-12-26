//! Agent status and the agent's small state files. Port of `AgentStatus.swift`.
//!
//! macOS broadcasts the status through a Darwin notification state (`notify_set_state`). Linux has no equivalent, so
//! the agent writes it as JSON to `Paths::agent_state()` (`$XDG_RUNTIME_DIR/keyloom/agent-state.json`) and the app
//! watches that file with inotify. The packed `u64` form is kept for the IPC status message and for parity.
//! Informational only: any process of the user can write the file.

use std::fs::{self, File, OpenOptions, Permissions};
use std::io::{Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AgentStatus {
    pub pid: i32,
    pub running: bool,
    pub paused: bool,
    /// macOS: Input Monitoring denied. Linux: keyloom-inputd refused or is unreachable (no key events arrive).
    pub input_monitoring_denied: bool,
    /// macOS: Accessibility (event posting) denied. Linux: inputd's virtual keyboard is unavailable.
    pub post_event_denied: bool,
    pub crash_loop: bool,
    /// macOS Secure Input. Never set on Linux (no equivalent exists); flag value 32.
    pub secure_input_active: bool,
    /// The last expansion had a line break or control character, was aimed at a terminal and was not typed; cleared by
    /// the next expansion that is typed. Flag value 64.
    pub multiline_blocked: bool,
}

impl AgentStatus {
    /// Layout: pid in the high 32 bits, flags in the low bits. State 0 means the agent hasn't published.
    pub fn from_state(state: u64) -> Self {
        let f = state & 0xFFFF_FFFF;
        AgentStatus {
            pid: (state >> 32) as u32 as i32,
            running: f & 1 != 0,
            paused: f & 2 != 0,
            input_monitoring_denied: f & 4 != 0,
            post_event_denied: f & 8 != 0,
            crash_loop: f & 16 != 0,
            secure_input_active: f & 32 != 0,
            multiline_blocked: f & 64 != 0,
        }
    }

    pub fn state(&self) -> u64 {
        let flags = [
            self.running,
            self.paused,
            self.input_monitoring_denied,
            self.post_event_denied,
            self.crash_loop,
            self.secure_input_active,
            self.multiline_blocked,
        ];
        let f = flags
            .iter()
            .enumerate()
            .fold(0u64, |f, (i, &on)| if on { f | 1 << i } else { f });
        u64::from(self.pid as u32) << 32 | f
    }

    /// Writes the status file (0600, never through a symlink). False if it couldn't be written.
    pub fn publish(&self, path: &Path) -> bool {
        serde_json::to_vec(self).is_ok_and(|json| AgentStateFile::write(path, &json))
    }

    /// The published status; None if missing, unreadable or invalid (the agent hasn't published, or a write is in
    /// progress: the watcher reads again on the next change).
    pub fn load(path: &Path) -> Option<Self> {
        serde_json::from_slice(&AgentStateFile::read(path)?).ok()
    }
}

/// The agent's small marker/state files (`agent-paused`, `agent-starts`, `agent-crash-loop`, the status file). Read
/// bounded and written 0600 from creation; symlinks, FIFOs and oversized files are refused. Same-user writable
/// preferences, not a security control.
pub struct AgentStateFile;

impl AgentStateFile {
    pub const MAX_BYTES: u64 = 4096;

    fn open(path: &Path, options: &mut OpenOptions) -> Option<File> {
        let file = options
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
            .ok()?;
        file.metadata()
            .ok()
            .filter(|m| m.file_type().is_file())
            .map(|_| file)
    }

    /// Contents of a regular file of at most `MAX_BYTES`; None if missing, a symlink, not a regular file, or too large.
    pub fn read(path: &Path) -> Option<Vec<u8>> {
        let file = Self::open(path, OpenOptions::new().read(true))?;
        if file.metadata().ok()?.len() > Self::MAX_BYTES {
            return None;
        }
        let mut data = Vec::new();
        file.take(Self::MAX_BYTES).read_to_end(&mut data).ok()?;
        Some(data)
    }

    pub fn exists(path: &Path) -> bool {
        Self::read(path).is_some()
    }

    /// Creates or replaces the file's contents with mode 0600. Refuses symlinks and non-regular files.
    pub fn write(path: &Path, data: &[u8]) -> bool {
        let Some(mut file) = Self::open(
            path,
            OpenOptions::new().write(true).create(true).mode(0o600),
        ) else {
            return false;
        };
        file.set_permissions(Permissions::from_mode(0o600)).is_ok()
            && file.set_len(0).is_ok()
            && file.write_all(data).is_ok()
    }

    /// Removes a symlink itself, never its target.
    pub fn remove(path: &Path) {
        let _ = fs::remove_file(path);
    }
}
