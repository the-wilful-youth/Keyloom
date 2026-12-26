//! Where Keyloom keeps its files on Linux (DESIGN.md "Files"). Every process resolves paths here, so the app, agent
//! and CLI always agree. `KEYLOOM_HOME` replaces all roots (tests and isolated sessions): data, config and runtime
//! then live under it.

use std::env;
use std::path::PathBuf;

/// Installed agent binary that keyloom-inputd accepts (DESIGN.md "keyloom-inputd").
pub const INSTALLED_AGENT: &str = "/usr/libexec/keyloom/keyloom-agent";
/// keyloom-inputd's socket (systemd RuntimeDirectory=keyloom).
pub const INPUTD_SOCKET: &str = "/run/keyloom/inputd.sock";
/// Desktop application id (GApplication, .desktop file, D-Bus name).
pub const APP_ID: &str = "io.github.the_wilful_youth.Keyloom";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    pub data: PathBuf,
    pub config: PathBuf,
    pub runtime: PathBuf,
}

impl Paths {
    /// From the process environment.
    pub fn resolve() -> Self {
        Self::from_env(|k| {
            env::var_os(k)
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
        })
    }

    /// `get` returns an absolute path for a variable or None (relative XDG values are ignored, per the spec).
    pub fn from_env(get: impl Fn(&str) -> Option<PathBuf>) -> Self {
        if let Some(root) = get("KEYLOOM_HOME") {
            return Paths {
                data: root.join("data"),
                config: root.join("config"),
                runtime: root.join("run"),
            };
        }
        let home = get("HOME").unwrap_or_else(|| PathBuf::from("/"));
        let data = get("XDG_DATA_HOME")
            .unwrap_or_else(|| home.join(".local/share"))
            .join("keyloom");
        let config = get("XDG_CONFIG_HOME")
            .unwrap_or_else(|| home.join(".config"))
            .join("keyloom");
        // No XDG_RUNTIME_DIR (rare: no logind session): a private directory under the data root instead of /tmp.
        let runtime = get("XDG_RUNTIME_DIR")
            .map(|r| r.join("keyloom"))
            .unwrap_or_else(|| data.join("run"));
        Paths {
            data,
            config,
            runtime,
        }
    }

    pub fn database(&self) -> PathBuf {
        self.data.join("keyloom.db")
    }
    pub fn backups(&self) -> PathBuf {
        self.data.join("Backups")
    }
    pub fn secrets(&self) -> PathBuf {
        self.data.join("secrets")
    }
    pub fn settings(&self) -> PathBuf {
        self.config.join("settings.json")
    }
    pub fn agent_socket(&self) -> PathBuf {
        self.runtime.join("agent.sock")
    }
    pub fn agent_state(&self) -> PathBuf {
        self.runtime.join("agent-state.json")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn with(vars: &[(&str, &str)]) -> Paths {
        let m: HashMap<String, PathBuf> = vars
            .iter()
            .map(|(k, v)| (k.to_string(), PathBuf::from(v)))
            .collect();
        Paths::from_env(|k| m.get(k).cloned())
    }

    #[test]
    fn xdg_defaults_and_overrides() {
        let p = with(&[("HOME", "/home/ada"), ("XDG_RUNTIME_DIR", "/run/user/1000")]);
        assert_eq!(
            p.database(),
            PathBuf::from("/home/ada/.local/share/keyloom/keyloom.db")
        );
        assert_eq!(
            p.settings(),
            PathBuf::from("/home/ada/.config/keyloom/settings.json")
        );
        assert_eq!(
            p.agent_socket(),
            PathBuf::from("/run/user/1000/keyloom/agent.sock")
        );
        let x = with(&[
            ("HOME", "/home/ada"),
            ("XDG_DATA_HOME", "/d"),
            ("XDG_CONFIG_HOME", "/c"),
        ]);
        assert_eq!(x.database(), PathBuf::from("/d/keyloom/keyloom.db"));
        assert_eq!(x.runtime, PathBuf::from("/d/keyloom/run"));
    }

    #[test]
    fn keyloom_home_replaces_every_root() {
        let p = with(&[
            ("HOME", "/home/ada"),
            ("KEYLOOM_HOME", "/tmp/k"),
            ("XDG_RUNTIME_DIR", "/run/user/1000"),
        ]);
        assert_eq!(
            p,
            Paths {
                data: "/tmp/k/data".into(),
                config: "/tmp/k/config".into(),
                runtime: "/tmp/k/run".into()
            }
        );
    }
}
