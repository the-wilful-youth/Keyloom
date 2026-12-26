//! Fail-closed test-database isolation for runtime validation sessions (port of `TestIsolation.swift`).
//!
//! A marker file, `test-isolation` in the real data directory (`$XDG_DATA_HOME/keyloom/test-isolation`, resolved
//! without `KEYLOOM_HOME`), names a disposable database. While it exists, every Keyloom process (systemd user agent,
//! app, CLI) uses that database, even after a restart and without any environment variable. If the marker is invalid,
//! processes refuse to start (exit 78, EX_CONFIG) instead of falling back to the real database. No marker: normal
//! behaviour, unchanged.

use crate::paths::{resolve_symlinks, standardize};
use keyloom_core::Paths;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub message: String,
}

impl Refusal {
    pub fn new(message: impl Into<String>) -> Self {
        Refusal {
            message: message.into(),
        }
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Refusal {}

pub type Resolution = Result<Option<PathBuf>, Refusal>;

/// Process-wide memory of the first test database resolved. Tests use a fresh instance.
#[derive(Debug, Default)]
pub struct Latch {
    bound: Mutex<Option<PathBuf>>,
}

impl Latch {
    pub const fn new() -> Self {
        Latch {
            bound: Mutex::new(None),
        }
    }

    pub fn is_bound(&self) -> bool {
        self.bound
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some()
    }

    fn check(&self, result: Resolution) -> Resolution {
        let mut bound = self.bound.lock().unwrap_or_else(|e| e.into_inner());
        let Some(b) = bound.as_ref() else {
            if let Ok(Some(url)) = &result {
                *bound = Some(url.clone());
            }
            return result;
        };
        match &result {
            Ok(Some(url)) if url == b => result,
            Err(_) => result,
            _ => Err(Refusal::new(format!(
                "this process was bound to the test database {}; the test-isolation marker is now missing or points \
                 elsewhere (restart the process)",
                b.display()
            ))),
        }
    }
}

static PROCESS_LATCH: Latch = Latch::new();

pub struct TestIsolation;

impl TestIsolation {
    /// EX_CONFIG: systemd's `Restart=on-failure` is told not to restart it (`RestartPreventExitStatus=78`).
    pub const EXIT_CODE: i32 = 78;

    /// The real data directory (`KEYLOOM_HOME` ignored: the marker must protect the real data even when it is set).
    pub fn support_directory() -> PathBuf {
        Paths::from_env(|k| {
            if k == "KEYLOOM_HOME" {
                return None;
            }
            std::env::var_os(k)
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
        })
        .data
    }

    pub fn marker_path(support: &Path) -> PathBuf {
        support.join("test-isolation")
    }

    /// `Ok(None)`: no isolation configured. `Ok(Some(path))`: use this test database. `Err`: refuse to start.
    /// Latched: once a process has resolved a test database, a later missing or different marker refuses instead of
    /// switching (e.g. to the real database after teardown removed the marker under a still-running process).
    pub fn resolve() -> Resolution {
        Self::resolve_in(
            &Self::support_directory(),
            &|k| std::env::var(k).ok(),
            &PROCESS_LATCH,
        )
    }

    pub fn resolve_in(
        support: &Path,
        env: &dyn Fn(&str) -> Option<String>,
        latch: &Latch,
    ) -> Resolution {
        latch.check(Self::evaluate(support, env))
    }

    /// True when this process is, or must be treated as, in an isolated session: bound to a test database, a marker
    /// resolves now, or isolation is refused (fail closed). Callers then skip production side effects (Secret Service,
    /// autostart entries, the agent's systemd unit).
    pub fn is_active() -> bool {
        Self::is_active_in(
            &Self::support_directory(),
            &|k| std::env::var(k).ok(),
            &PROCESS_LATCH,
        )
    }

    pub fn is_active_in(
        support: &Path,
        env: &dyn Fn(&str) -> Option<String>,
        latch: &Latch,
    ) -> bool {
        if latch.is_bound() {
            return true;
        }
        !matches!(Self::resolve_in(support, env, latch), Ok(None))
    }

    fn evaluate(support: &Path, env: &dyn Fn(&str) -> Option<String>) -> Resolution {
        let marker = Self::marker_path(support);
        // lstat: a dangling symlink must not read as "no marker" (fail open), and a symlink to a FIFO or device must
        // not be read unbounded. Only a missing marker means normal behaviour; anything else unusual refuses.
        let info = match std::fs::symlink_metadata(&marker) {
            Ok(i) => i,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => {
                return Err(Refusal::new(format!(
                    "the test-isolation marker can't be checked ({e})"
                )));
            }
        };
        if !info.file_type().is_file() {
            return Err(Refusal::new(
                "the test-isolation marker must be a regular file, not a link or special file",
            ));
        }
        let text = std::fs::read(&marker)
            .ok()
            .and_then(|b| String::from_utf8(b).ok());
        let path = text
            .as_deref()
            .and_then(|t| {
                t.split([
                    '\n', '\r', '\u{0B}', '\u{0C}', '\u{85}', '\u{2028}', '\u{2029}',
                ])
                .find(|s| !s.is_empty())
            })
            .map(|s| s.trim_matches(|c: char| c.is_whitespace()).to_string())
            .filter(|s| !s.is_empty());
        let Some(path) = path else {
            return Err(Refusal::new(
                "the test-isolation marker is unreadable or empty",
            ));
        };
        if !path.starts_with('/') {
            return Err(Refusal::new(format!(
                "the test database path isn't absolute: {path}"
            )));
        }
        let requested = standardize(Path::new(&path));
        let parent_path = standardize(&resolve_symlinks(
            requested.parent().unwrap_or(Path::new("/")),
        ));
        let url = parent_path.join(requested.file_name().unwrap_or_default());
        let lower = |p: &Path| p.to_string_lossy().to_lowercase();
        let support_l = lower(&standardize(&resolve_symlinks(support)));
        let resolved_l = lower(&standardize(&resolve_symlinks(&url)));
        let parent_l = lower(&parent_path);
        let inside = |p: &str| p == support_l || p.starts_with(&format!("{support_l}/"));
        if inside(&resolved_l) || inside(&parent_l) {
            return Err(Refusal::new(format!(
                "the test database must not live in the real data folder: {}",
                url.display()
            )));
        }
        let file = match std::fs::symlink_metadata(&url) {
            Ok(f) if f.file_type().is_file() => f,
            _ => {
                return Err(Refusal::new(format!(
                    "the test database must be an existing regular file: {}",
                    url.display()
                )));
            }
        };
        if file.nlink() != 1 {
            return Err(Refusal::new(format!(
                "the test database must be a separate copy, not a hard link: {}",
                url.display()
            )));
        }
        let differing = env("KEYLOOM_DB")
            .filter(|e| !e.is_empty() && standardize(&resolve_symlinks(Path::new(e))) != url);
        if let Some(e) = differing {
            return Err(Refusal::new(format!(
                "KEYLOOM_DB ({e}) differs from the test database ({})",
                url.display()
            )));
        }
        Ok(Some(url))
    }

    /// Call first thing in every entry point: exits with `EXIT_CODE` if isolation is configured but invalid.
    pub fn enforce(process: &str) {
        if let Err(r) = Self::resolve() {
            eprintln!(
                "{process}: refusing to start: {} (test isolation)",
                r.message
            );
            std::process::exit(Self::EXIT_CODE);
        }
    }
}
