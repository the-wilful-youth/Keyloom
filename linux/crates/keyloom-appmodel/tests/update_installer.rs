//! Linux counterpart of UpdateInstallerTests: the package check, the pkexec + package-manager command per format,
//! refusals (tarball, wrong package, isolation) and the agent restart and relaunch. Every command goes to a recording
//! fake; nothing is installed, restarted or spawned.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use keyloom_appmodel::update_installer::UpdateInstaller;
use keyloom_service::{CommandOutput, CommandRunner};
use keyloom_update::PackageFormat;

#[derive(Default)]
struct FakeRunner {
    calls: Mutex<Vec<Vec<String>>>,
    /// Answer per program (first word); default: success with no output.
    answers: Mutex<Vec<(String, CommandOutput)>>,
}

impl FakeRunner {
    fn answer(self: &Arc<Self>, program: &str, status: i32, output: &str) -> Arc<Self> {
        self.answers
            .lock()
            .unwrap()
            .push((program.into(), CommandOutput::new(status, output)));
        self.clone()
    }
    fn calls(&self) -> Vec<Vec<String>> {
        self.calls.lock().unwrap().clone()
    }
    fn programs(&self) -> Vec<String> {
        self.calls().into_iter().map(|c| c[0].clone()).collect()
    }
}

impl CommandRunner for FakeRunner {
    fn run(&self, program: &str, args: &[&str], _timeout: Duration) -> CommandOutput {
        let mut call = vec![program.to_string()];
        call.extend(args.iter().map(|a| a.to_string()));
        self.calls.lock().unwrap().push(call);
        self.answers
            .lock()
            .unwrap()
            .iter()
            .find(|(p, _)| p == program)
            .map(|(_, o)| o.clone())
            .unwrap_or_else(|| CommandOutput::new(0, ""))
    }
}

fn all_commands(_: &str) -> bool {
    true
}

fn installer(format: PackageFormat, runner: &Arc<FakeRunner>) -> UpdateInstaller {
    UpdateInstaller::new(format, runner.clone()).with_commands(Arc::new(all_commands))
}

const DEB: &str = "/tmp/Keyloom-update-x/keyloom-1.1.1-x86_64.deb";
const RPM: &str = "/tmp/Keyloom-update-x/keyloom-1.1.1-x86_64.rpm";

fn deb_fields(version: &str) -> String {
    format!("Package: keyloom\nVersion: {version}\n")
}

#[test]
fn installs_a_deb_with_pkexec_and_apt_after_checking_the_package() {
    let runner = Arc::new(FakeRunner::default()).answer("dpkg-deb", 0, &deb_fields("1.1.1"));
    installer(PackageFormat::Deb, &runner)
        .install(Path::new(DEB), "1.1.1")
        .unwrap();
    assert_eq!(
        runner.calls(),
        [
            vec!["dpkg-deb", "--field", DEB, "Package", "Version"],
            vec!["pkexec", "apt-get", "install", "-y", DEB],
        ]
    );
}

#[test]
fn installs_an_rpm_with_dnf_or_zypper() {
    let fields = "Package: keyloom\nVersion: 1.2.0~beta.1\n"; // RPM versions use ~ for SemVer's -
    let runner = Arc::new(FakeRunner::default()).answer("rpm", 0, fields);
    installer(PackageFormat::Rpm, &runner)
        .install(Path::new(RPM), "1.2.0-beta.1")
        .unwrap();
    assert_eq!(runner.calls()[1], ["pkexec", "dnf", "install", "-y", RPM]);
    assert_eq!(runner.calls()[0][..3], ["rpm", "-qp", "--queryformat"]);

    let runner = Arc::new(FakeRunner::default()).answer("rpm", 0, fields);
    UpdateInstaller::new(PackageFormat::Rpm, runner.clone())
        .with_commands(Arc::new(|c| c != "dnf"))
        .install(Path::new(RPM), "1.2.0-beta.1")
        .unwrap();
    assert_eq!(
        runner.calls()[1],
        [
            "pkexec",
            "zypper",
            "--non-interactive",
            "install",
            "--allow-unsigned-rpm",
            RPM
        ]
    );
}

#[test]
fn refuses_a_package_that_isnt_keyloom_at_the_expected_version() {
    for (output, expected, needle) in [
        ("Package: other\nVersion: 1.1.1\n", "1.1.1", "isn't Keyloom"),
        (
            "Package: keyloom\nVersion: 1.2.0\n",
            "1.1.1",
            "version 1.2.0, not 1.1.1",
        ),
        ("Package: keyloom\n", "1.1.1", "version unknown"),
    ] {
        let runner = Arc::new(FakeRunner::default()).answer("dpkg-deb", 0, output);
        let e = installer(PackageFormat::Deb, &runner)
            .install(Path::new(DEB), expected)
            .unwrap_err();
        assert!(e.description.contains(needle), "{e}");
        assert!(!runner.programs().contains(&"pkexec".to_string()));
    }
    let runner = Arc::new(FakeRunner::default()).answer("dpkg-deb", 2, "not a debian archive");
    let e = installer(PackageFormat::Deb, &runner)
        .install(Path::new(DEB), "1.1.1")
        .unwrap_err();
    assert!(e.description.contains("couldn't be read"));
}

#[test]
fn refuses_tarball_installs_and_explains_the_manual_steps() {
    for format in [PackageFormat::TarGz, PackageFormat::Unknown] {
        let runner = Arc::new(FakeRunner::default());
        let i = installer(format, &runner);
        assert!(
            i.why_not_installable()
                .unwrap()
                .contains("wasn't installed from a .deb or .rpm")
        );
        assert!(i.install(Path::new("/tmp/k.tar.gz"), "1.1.1").is_err());
        assert!(runner.calls().is_empty());
        assert_eq!(i.install_command(Path::new("/tmp/k.tar.gz")), None);
        let steps = i.manual_steps(Path::new("/tmp/keyloom-1.1.1-x86_64.tar.gz"));
        assert!(
            steps.contains("sudo ./install.sh") && steps.contains("AUR"),
            "{steps}"
        );
    }
    let runner = Arc::new(FakeRunner::default());
    assert!(
        installer(PackageFormat::Deb, &runner)
            .manual_steps(Path::new(DEB))
            .contains("sudo apt-get install -y")
    );
}

#[test]
fn refuses_without_pkexec_or_a_package_manager() {
    let runner = Arc::new(FakeRunner::default());
    let no_pkexec = UpdateInstaller::new(PackageFormat::Deb, runner.clone())
        .with_commands(Arc::new(|c| c != "pkexec"));
    assert!(no_pkexec.why_not_installable().unwrap().contains("pkexec"));
    let no_apt = UpdateInstaller::new(PackageFormat::Deb, runner.clone())
        .with_commands(Arc::new(|c| c != "apt-get"));
    assert!(no_apt.why_not_installable().unwrap().contains("apt-get"));
    let no_rpm_tool = UpdateInstaller::new(PackageFormat::Rpm, runner.clone())
        .with_commands(Arc::new(|c| c == "pkexec"));
    assert!(
        no_rpm_tool
            .why_not_installable()
            .unwrap()
            .contains("dnf nor zypper")
    );
    assert!(no_pkexec.install(Path::new(DEB), "1.1.1").is_err());
    assert!(runner.calls().is_empty());
    assert_eq!(
        installer(PackageFormat::Deb, &runner).why_not_installable(),
        None
    );
}

#[test]
fn refuses_a_file_of_the_wrong_kind() {
    let runner = Arc::new(FakeRunner::default());
    let e = installer(PackageFormat::Deb, &runner)
        .install(Path::new(RPM), "1.1.1")
        .unwrap_err();
    assert!(e.description.contains(".deb"));
    assert!(runner.calls().is_empty());
}

#[test]
fn package_manager_failures_are_explained() {
    for (status, needle) in [
        (126, "password prompt was cancelled"),
        (127, "wasn't accepted"),
        (100, "exit status 100"),
        (keyloom_service::TIMED_OUT, "didn't finish"),
    ] {
        let runner = Arc::new(FakeRunner::default())
            .answer("dpkg-deb", 0, &deb_fields("1.1.1"))
            .answer(
                "pkexec",
                status,
                "Reading package lists...\nE: Unmet dependencies\n",
            );
        let e = installer(PackageFormat::Deb, &runner)
            .install(Path::new(DEB), "1.1.1")
            .unwrap_err();
        assert!(e.description.contains(needle), "{status}: {e}");
    }
    let runner = Arc::new(FakeRunner::default())
        .answer("dpkg-deb", 0, &deb_fields("1.1.1"))
        .answer("pkexec", 100, "E: Unmet dependencies\n");
    let e = installer(PackageFormat::Deb, &runner)
        .install(Path::new(DEB), "1.1.1")
        .unwrap_err();
    assert!(e.description.contains("Unmet dependencies"));
}

#[test]
fn test_isolation_refuses_installing_and_restarting() {
    let runner = Arc::new(FakeRunner::default());
    let i = installer(PackageFormat::Deb, &runner).with_isolation(Arc::new(|| true));
    assert_eq!(
        i.install(Path::new(DEB), "1.1.1").unwrap_err().description,
        UpdateInstaller::ISOLATION_MESSAGE
    );
    assert!(i.restart_agent().is_err());
    assert!(i.install_update(Path::new(DEB), "1.1.1").is_err());
    assert!(runner.calls().is_empty());
}

#[test]
fn install_update_restarts_a_running_agent_onto_the_new_binary() {
    let runner = Arc::new(FakeRunner::default()).answer("dpkg-deb", 0, &deb_fields("1.1.1"));
    installer(PackageFormat::Deb, &runner)
        .install_update(Path::new(DEB), "1.1.1")
        .unwrap();
    assert_eq!(
        runner.calls()[2],
        [
            "systemctl",
            "--user",
            "try-restart",
            "keyloom-agent.service"
        ]
    );

    // A failed agent restart doesn't fail the update: the new app restarts an old agent at launch.
    let runner = Arc::new(FakeRunner::default())
        .answer("dpkg-deb", 0, &deb_fields("1.1.1"))
        .answer("systemctl", 1, "Failed to connect to bus");
    let i = installer(PackageFormat::Deb, &runner);
    assert!(i.install_update(Path::new(DEB), "1.1.1").is_ok());
    assert!(
        i.restart_agent()
            .unwrap_err()
            .description
            .contains("Failed to connect to bus")
    );
}

#[test]
fn relaunch_passes_pid_and_path_as_arguments() {
    type Spawned = Arc<Mutex<Vec<(String, Vec<String>)>>>;
    let spawned: Spawned = Arc::default();
    let s = spawned.clone();
    let runner = Arc::new(FakeRunner::default());
    let i = installer(PackageFormat::Deb, &runner).with_spawner(Arc::new(move |p, a| {
        s.lock().unwrap().push((p.to_string(), a.to_vec()));
        Ok(())
    }));
    i.relaunch(Path::new("/usr/bin/keyloom app; rm -rf ~"), 4242)
        .unwrap();
    let (program, args) = spawned.lock().unwrap()[0].clone();
    assert_eq!(program, "/bin/sh");
    assert_eq!(args[0], "-c");
    assert!(!args[1].contains("keyloom app")); // the path is $2, never part of the script
    assert_eq!(args[2..], ["sh", "4242", "/usr/bin/keyloom app; rm -rf ~"]);
}

#[test]
fn the_tarball_marker_decides_the_install_format() {
    let dir = tempfile::tempdir().unwrap();
    let marker: PathBuf = dir.path().join("installed-files");
    let deb_system = |c: &str| ["dpkg", "apt-get"].contains(&c);
    assert_eq!(
        UpdateInstaller::installed_format(&marker, deb_system),
        PackageFormat::Deb
    );
    std::fs::write(&marker, "/usr/bin/keyloom\n").unwrap();
    assert_eq!(
        UpdateInstaller::installed_format(&marker, deb_system),
        PackageFormat::TarGz
    );
    assert_eq!(
        UpdateInstaller::installed_format(Path::new("/nonexistent"), |_| false),
        PackageFormat::TarGz
    );
}
