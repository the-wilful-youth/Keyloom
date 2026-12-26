//! Linux only: which release artifact fits the running system.

use serde::{Deserialize, Serialize};
use std::path::Path;

/// CPU architecture of an artifact, named as `std::env::consts::ARCH` names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Arch {
    #[serde(rename = "x86_64")]
    X86_64,
    #[serde(rename = "aarch64")]
    Aarch64,
    /// An architecture a newer manifest lists; never chosen, so old clients keep working.
    #[serde(other)]
    Unknown,
}

/// Package format of an artifact.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PackageFormat {
    #[serde(rename = "deb")]
    Deb,
    #[serde(rename = "rpm")]
    Rpm,
    #[serde(rename = "tar.gz")]
    TarGz,
    /// A format a newer manifest lists; never chosen.
    #[serde(other)]
    Unknown,
}

impl Arch {
    pub fn from_name(name: &str) -> Arch {
        match name {
            "x86_64" => Arch::X86_64,
            "aarch64" => Arch::Aarch64,
            _ => Arch::Unknown,
        }
    }

    /// The architecture this binary was built for.
    pub fn current() -> Arch {
        Self::from_name(std::env::consts::ARCH)
    }
}

impl std::fmt::Display for Arch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Arch::X86_64 => "x86_64",
            Arch::Aarch64 => "aarch64",
            Arch::Unknown => "unknown",
        })
    }
}

impl std::fmt::Display for PackageFormat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            PackageFormat::Deb => "deb",
            PackageFormat::Rpm => "rpm",
            PackageFormat::TarGz => "tar.gz",
            PackageFormat::Unknown => "unknown",
        })
    }
}

impl PackageFormat {
    /// The format the system's package manager installs, from which commands exist (`has_command`, injected so tests
    /// never look at the machine): dpkg + apt → deb; rpm + dnf or zypper → rpm; otherwise the tarball. dpkg is checked
    /// first because Debian-family systems sometimes have the `rpm` tool installed too.
    /// A tarball install on a deb/rpm distro must pass `TarGz` itself (the installer knows how it was installed).
    pub fn detect(has_command: impl Fn(&str) -> bool) -> PackageFormat {
        if has_command("dpkg") && (has_command("apt-get") || has_command("apt")) {
            PackageFormat::Deb
        } else if has_command("rpm") && (has_command("dnf") || has_command("zypper")) {
            PackageFormat::Rpm
        } else {
            PackageFormat::TarGz
        }
    }
}

/// True if an executable file `name` is on `$PATH` (or in /usr/bin, /bin, /usr/sbin, /sbin when `PATH` is unset).
pub fn command_exists(name: &str) -> bool {
    let path = std::env::var_os("PATH").unwrap_or_else(|| "/usr/bin:/bin:/usr/sbin:/sbin".into());
    std::env::split_paths(&path).any(|dir| is_executable(&dir.join(name)))
}

fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_the_package_manager() {
        let has = |list: &'static [&'static str]| move |c: &str| list.contains(&c);
        assert_eq!(
            PackageFormat::detect(has(&["dpkg", "apt-get"])),
            PackageFormat::Deb
        );
        assert_eq!(
            PackageFormat::detect(has(&["dpkg", "apt", "rpm", "zypper"])),
            PackageFormat::Deb
        );
        assert_eq!(
            PackageFormat::detect(has(&["rpm", "dnf"])),
            PackageFormat::Rpm
        );
        assert_eq!(
            PackageFormat::detect(has(&["rpm", "zypper"])),
            PackageFormat::Rpm
        );
        assert_eq!(PackageFormat::detect(has(&["rpm"])), PackageFormat::TarGz); // rpm tool alone: not an rpm distro
        assert_eq!(PackageFormat::detect(has(&["dpkg"])), PackageFormat::TarGz);
        assert_eq!(
            PackageFormat::detect(has(&["pacman"])),
            PackageFormat::TarGz
        );
    }

    #[test]
    fn arch_names() {
        assert_eq!(Arch::from_name("x86_64"), Arch::X86_64);
        assert_eq!(Arch::from_name("aarch64"), Arch::Aarch64);
        assert_eq!(Arch::from_name("riscv64"), Arch::Unknown);
        assert_eq!(Arch::current(), Arch::from_name(std::env::consts::ARCH));
    }

    #[test]
    fn finds_commands_on_path() {
        assert!(command_exists("sh"));
        assert!(!command_exists("keyloom-no-such-command-xyz"));
    }
}
