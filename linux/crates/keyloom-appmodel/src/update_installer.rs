//! "Install and Restart" for a verified update package (Linux counterpart of `UpdateInstaller.swift`; DESIGN.md
//! "Updates"). The package's checksum is already pinned by the signed manifest (`UpdateChecker::download`); on top of
//! that the package must name itself `keyloom` at the expected version. It is installed by the system package manager
//! through `pkexec` (one administrator prompt), then the running agent is restarted onto the new binary and the app
//! relaunched. A tarball (or AUR, or unknown) install can't update itself: the caller shows the file and
//! `manual_steps`.
//!
//! Threading: every method blocks (the package manager can take minutes); the GTK layer runs `install_update` on a
//! worker thread and, on success, calls `relaunch` and quits. All commands go through the injected `CommandRunner`
//! and spawner, so tests never run pkexec, a package manager or systemctl.

use std::fmt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use keyloom_core::isolation;
use keyloom_service::{AGENT_UNIT, CommandRunner, DEFAULT_APP_EXECUTABLE, SystemRunner};
use keyloom_storage::TestIsolation;
use keyloom_update::PackageFormat;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub description: String,
}

impl Failure {
    fn new(d: impl Into<String>) -> Self {
        Failure {
            description: d.into(),
        }
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.description)
    }
}

impl std::error::Error for Failure {}

/// Starts a detached process (the relaunch helper). Injected so tests never spawn anything.
pub type Spawner = Arc<dyn Fn(&str, &[String]) -> std::io::Result<()> + Send + Sync>;

pub struct UpdateInstaller {
    format: PackageFormat,
    runner: Arc<dyn CommandRunner + Send + Sync>,
    has_command: Arc<dyn Fn(&str) -> bool + Send + Sync>,
    is_test_isolated: Arc<dyn Fn() -> bool + Send + Sync>,
    spawn: Spawner,
}

impl UpdateInstaller {
    /// Written by the tarball's install.sh; its presence means this copy didn't come from a .deb or .rpm package.
    pub const TARBALL_MARKER: &'static str = "/usr/libexec/keyloom/installed-files";
    /// The package manager may download dependencies and run scripts; the pkexec prompt waits for the user too.
    pub const INSTALL_TIMEOUT: Duration = Duration::from_secs(30 * 60);
    const QUERY_TIMEOUT: Duration = Duration::from_secs(30);
    pub const PACKAGE_NAME: &'static str = "keyloom";
    /// The alert text under the release notes when the update can be installed.
    pub const INSTALL_EXPLANATION: &'static str = "Keyloom asks for your administrator password, installs the update with your package manager, restarts the expansion agent and opens again. Your snippets and settings are kept.";
    pub const ISOLATION_MESSAGE: &'static str =
        "Test isolation is active: installed packages and the background agent are left unchanged.";

    /// The real system: the install format of this copy, `systemctl`/pkexec through `SystemRunner`.
    pub fn system() -> Self {
        UpdateInstaller::new(
            Self::installed_format(
                Path::new(Self::TARBALL_MARKER),
                keyloom_update::command_exists,
            ),
            Arc::new(SystemRunner),
        )
        .with_isolation(Arc::new(TestIsolation::is_active))
    }

    pub fn new(format: PackageFormat, runner: Arc<dyn CommandRunner + Send + Sync>) -> Self {
        UpdateInstaller {
            format,
            runner,
            has_command: Arc::new(keyloom_update::command_exists),
            is_test_isolated: Arc::new(|| false),
            spawn: Arc::new(spawn_detached),
        }
    }

    pub fn with_commands(mut self, has_command: Arc<dyn Fn(&str) -> bool + Send + Sync>) -> Self {
        self.has_command = has_command;
        self
    }

    pub fn with_isolation(mut self, is_test_isolated: Arc<dyn Fn() -> bool + Send + Sync>) -> Self {
        self.is_test_isolated = is_test_isolated;
        self
    }

    pub fn with_spawner(mut self, spawn: Spawner) -> Self {
        self.spawn = spawn;
        self
    }

    /// How this copy was installed: the tarball marker wins (install.sh on a deb/rpm distro), otherwise the system's
    /// package manager (`PackageFormat::detect`; no dpkg/rpm tooling → tarball).
    pub fn installed_format(
        tarball_marker: &Path,
        has_command: impl Fn(&str) -> bool,
    ) -> PackageFormat {
        if tarball_marker.exists() {
            PackageFormat::TarGz
        } else {
            PackageFormat::detect(has_command)
        }
    }

    pub fn package_format(&self) -> PackageFormat {
        self.format
    }

    /// The privileged command that installs `file` (None for formats Keyloom doesn't install itself).
    pub fn install_command(&self, file: &Path) -> Option<Vec<String>> {
        let file = file.to_string_lossy().into_owned();
        let args: &[&str] = match self.format {
            PackageFormat::Deb => &["apt-get", "install", "-y"],
            PackageFormat::Rpm if (self.has_command)("dnf") => &["dnf", "install", "-y"],
            PackageFormat::Rpm => &[
                "zypper",
                "--non-interactive",
                "install",
                "--allow-unsigned-rpm",
            ],
            PackageFormat::TarGz | PackageFormat::Unknown => return None,
        };
        let mut all: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        all.push(file);
        Some(all)
    }

    /// None when Keyloom can install the update itself; otherwise why not (the caller shows the file instead).
    pub fn why_not_installable(&self) -> Option<String> {
        match self.format {
            PackageFormat::TarGz | PackageFormat::Unknown => {
                return Some("This copy of Keyloom wasn't installed from a .deb or .rpm package, so it can't update itself.".into());
            }
            PackageFormat::Deb if !(self.has_command)("apt-get") => {
                return Some(
                    "apt-get isn't available, so Keyloom can't install the update itself.".into(),
                );
            }
            PackageFormat::Rpm if !(self.has_command)("dnf") && !(self.has_command)("zypper") => {
                return Some("Neither dnf nor zypper is available, so Keyloom can't install the update itself.".into());
            }
            _ => {}
        }
        if !(self.has_command)("pkexec") {
            return Some("pkexec (polkit) isn't installed, so Keyloom can't ask for the administrator password to install the update.".into());
        }
        None
    }

    /// What to do by hand with a downloaded (verified) package, for every install format.
    pub fn manual_steps(&self, file: &Path) -> String {
        let f = file.display();
        match self.format {
            PackageFormat::Deb => format!("To update, run: sudo apt-get install -y {f}"),
            PackageFormat::Rpm => format!(
                "To update, run: sudo dnf install -y {f} (openSUSE: sudo zypper install --allow-unsigned-rpm {f})"
            ),
            PackageFormat::TarGz | PackageFormat::Unknown => format!(
                "To update: extract {f}, run sudo ./install.sh in the extracted folder, then open Keyloom again. If you installed Keyloom from the AUR, update the keyloom package with your AUR helper instead."
            ),
        }
    }

    /// Checks the package, then installs it with pkexec + the package manager. On any failure nothing was changed by
    /// Keyloom (the package manager rolls back its own failed transactions).
    pub fn install(&self, package: &Path, expected_version: &str) -> Result<(), Failure> {
        if (self.is_test_isolated)() {
            return Err(Failure::new(Self::ISOLATION_MESSAGE));
        }
        if let Some(reason) = self.why_not_installable() {
            return Err(Failure::new(reason));
        }
        let name = package
            .file_name()
            .map(|n| n.to_string_lossy())
            .unwrap_or_default();
        let ext = if self.format == PackageFormat::Deb {
            ".deb"
        } else {
            ".rpm"
        };
        if !name.ends_with(ext) {
            return Err(Failure::new(format!(
                "Only {ext} updates can be installed on this system."
            )));
        }
        self.check_package(package, expected_version)?;
        let command = self.install_command(package).unwrap_or_default();
        let args: Vec<&str> = command.iter().map(String::as_str).collect();
        let r = self.runner.run("pkexec", &args, Self::INSTALL_TIMEOUT);
        match r.status {
            0 => Ok(()),
            // pkexec(1): 126 = the authentication dialog was dismissed, 127 = not authorized.
            126 => Err(Failure::new(
                "The update wasn't installed: the password prompt was cancelled.",
            )),
            127 => Err(Failure::new(
                "The update wasn't installed: the administrator password wasn't accepted.",
            )),
            s if r.timed_out() => Err(Failure::new(format!(
                "The package manager didn't finish within {} minutes (status {s}). Check your package manager, then try again.",
                Self::INSTALL_TIMEOUT.as_secs() / 60
            ))),
            s => Err(Failure::new(format!(
                "The package manager couldn't install the update (exit status {s}). {}",
                last_lines(&r.output)
            ))),
        }
    }

    /// The package must be Keyloom at the version the signed manifest named (package versions use `~` where SemVer has
    /// `-`, so prereleases sort first: `0.2.0~beta.1`).
    fn check_package(&self, package: &Path, expected_version: &str) -> Result<(), Failure> {
        let file = package.to_string_lossy();
        let r = match self.format {
            PackageFormat::Deb => self.runner.run(
                "dpkg-deb",
                &["--field", &file, "Package", "Version"],
                Self::QUERY_TIMEOUT,
            ),
            _ => self.runner.run(
                "rpm",
                &[
                    "-qp",
                    "--queryformat",
                    "Package: %{NAME}\nVersion: %{VERSION}\n",
                    &file,
                ],
                Self::QUERY_TIMEOUT,
            ),
        };
        if !r.succeeded() {
            return Err(Failure::new(
                "The downloaded package couldn't be read. Nothing was installed.",
            ));
        }
        let field = |key: &str| {
            r.output
                .lines()
                .find_map(|l| l.strip_prefix(key).map(|v| v.trim().to_string()))
        };
        if field("Package:").as_deref() != Some(Self::PACKAGE_NAME) {
            return Err(Failure::new(
                "The package in the update isn't Keyloom. Nothing was installed.",
            ));
        }
        let expected = expected_version.replace('-', "~");
        match field("Version:") {
            Some(v) if v == expected => Ok(()),
            v => Err(Failure::new(format!(
                "The package in the update is version {}, not {expected}. Nothing was installed.",
                v.unwrap_or_else(|| "unknown".into())
            ))),
        }
    }

    /// Restarts a running agent onto the new binary (`try-restart`: a stopped agent stays stopped). Refused under test
    /// isolation (`keyloom_core::isolation`). If this fails, the new app's version check restarts it at launch.
    pub fn restart_agent(&self) -> Result<(), Failure> {
        if !isolation::allows_agent_command("restart", (self.is_test_isolated)()) {
            return Err(Failure::new(Self::ISOLATION_MESSAGE));
        }
        let r = self.runner.run(
            "systemctl",
            &["--user", "try-restart", AGENT_UNIT],
            Self::QUERY_TIMEOUT,
        );
        if r.succeeded() {
            Ok(())
        } else {
            Err(Failure::new(format!(
                "Couldn't restart the expansion agent: {}",
                last_lines(&r.output)
            )))
        }
    }

    /// `install`, then `restart_agent`. An agent restart failure doesn't fail the update (see `restart_agent`).
    pub fn install_update(&self, package: &Path, expected_version: &str) -> Result<(), Failure> {
        self.install(package, expected_version)?;
        let _ = self.restart_agent();
        Ok(())
    }

    /// Opens `app` (normally `/usr/bin/keyloom-app`) once process `pid` (this app) has exited. The caller quits right
    /// after. Arguments, not interpolation: the path is passed as `$2` and never parsed by the shell.
    pub fn relaunch(&self, app: &Path, pid: u32) -> Result<(), Failure> {
        let args = vec![
            "-c".to_string(),
            "while /bin/kill -0 \"$1\" 2>/dev/null; do /bin/sleep 0.2; done; exec \"$2\""
                .to_string(),
            "sh".to_string(),
            pid.to_string(),
            app.to_string_lossy().into_owned(),
        ];
        (self.spawn)("/bin/sh", &args)
            .map_err(|e| Failure::new(format!("Couldn't open Keyloom again: {e}")))
    }

    /// `relaunch` of the installed app after this process.
    pub fn relaunch_installed(&self) -> Result<(), Failure> {
        self.relaunch(Path::new(DEFAULT_APP_EXECUTABLE), std::process::id())
    }
}

fn spawn_detached(program: &str, args: &[String]) -> std::io::Result<()> {
    Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(drop)
}

/// The end of a tool's output for an error message (at most three lines, 400 characters).
fn last_lines(output: &str) -> String {
    let lines: Vec<&str> = output.lines().filter(|l| !l.trim().is_empty()).collect();
    let tail = lines[lines.len().saturating_sub(3)..].join(" ");
    tail.chars().take(400).collect()
}
