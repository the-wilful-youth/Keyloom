//! "Open Keyloom at login": an XDG autostart entry in `$XDG_CONFIG_HOME/autostart` (the counterpart of
//! `SMAppService.mainApp`). Independent of the agent, which systemd starts.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use keyloom_core::Paths;
use keyloom_core::paths::APP_ID;

/// The app's installed executable (DESIGN.md "Packaging").
pub const DEFAULT_APP_EXECUTABLE: &str = "/usr/bin/keyloom-app";
/// Passed by the autostart entry: the app starts in the tray only, without the main window.
pub const LOGIN_ARGUMENT: &str = "--login";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Autostart {
    pub dir: PathBuf,
}

impl Autostart {
    /// `Paths::config` is `$XDG_CONFIG_HOME/keyloom` (or `$KEYLOOM_HOME/config`), so its parent's `autostart` is the
    /// XDG autostart directory, and an isolated session writes under `KEYLOOM_HOME`, never the real one.
    pub fn new(paths: &Paths) -> Self {
        let base = paths.config.parent().unwrap_or(&paths.config);
        Autostart {
            dir: base.join("autostart"),
        }
    }

    pub fn path(&self) -> PathBuf {
        self.dir.join(format!("{APP_ID}.desktop"))
    }

    /// The entry exists and the desktop hasn't turned it off (`Hidden=true`, `X-GNOME-Autostart-enabled=false`, as
    /// GNOME Tweaks and KDE's autostart settings write).
    pub fn is_enabled(&self) -> bool {
        let Ok(text) = fs::read_to_string(self.path()) else {
            return false;
        };
        !text.lines().map(str::trim).any(|l| {
            l.eq_ignore_ascii_case("Hidden=true")
                || l.eq_ignore_ascii_case("X-GNOME-Autostart-enabled=false")
        })
    }

    /// Writes (atomically) or removes the entry. `executable`: the app binary (`DEFAULT_APP_EXECUTABLE` when
    /// installed from a package).
    pub fn set_enabled(&self, on: bool, executable: &Path) -> io::Result<()> {
        let path = self.path();
        if !on {
            return match fs::remove_file(&path) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            };
        }
        fs::create_dir_all(&self.dir)?;
        let tmp = self.dir.join(format!(".{APP_ID}.desktop.tmp"));
        fs::write(&tmp, entry(executable))?;
        fs::rename(&tmp, &path).inspect_err(|_| {
            let _ = fs::remove_file(&tmp);
        })
    }
}

fn entry(executable: &Path) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName=Keyloom\nComment=Open Keyloom in the background at login\n\
         Exec={} {LOGIN_ARGUMENT}\nIcon={APP_ID}\nTerminal=false\nNoDisplay=true\nX-GNOME-Autostart-enabled=true\n",
        quote_exec(&executable.to_string_lossy())
    )
}

/// Desktop Entry `Exec` quoting: the program in double quotes with `"`, `` ` ``, `$` and `\` escaped, `%` doubled (a
/// field code otherwise), and `\` doubled once more for the string-value escaping layer.
fn quote_exec(program: &str) -> String {
    let mut quoted = String::from("\"");
    for c in program.chars() {
        match c {
            '"' | '`' | '$' => {
                quoted.push_str("\\\\");
                quoted.push(c);
            }
            '\\' => quoted.push_str("\\\\\\\\"),
            '%' => quoted.push_str("%%"),
            c => quoted.push(c),
        }
    }
    quoted.push('"');
    quoted
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(root: &Path) -> Paths {
        Paths::from_env(|k| match k {
            "HOME" => Some(root.join("home")),
            "XDG_CONFIG_HOME" => Some(root.join("cfg")),
            _ => None,
        })
    }

    #[test]
    fn writes_reads_and_removes_the_entry() {
        let dir = tempfile::tempdir().unwrap();
        let a = Autostart::new(&paths(dir.path()));
        assert_eq!(
            a.path(),
            dir.path()
                .join("cfg/autostart/io.github.the_wilful_youth.Keyloom.desktop")
        );
        assert!(!a.is_enabled());
        a.set_enabled(false, Path::new(DEFAULT_APP_EXECUTABLE))
            .unwrap(); // nothing to remove: fine
        a.set_enabled(true, Path::new(DEFAULT_APP_EXECUTABLE))
            .unwrap();
        assert!(a.is_enabled());
        let text = fs::read_to_string(a.path()).unwrap();
        assert!(text.starts_with("[Desktop Entry]\n"));
        assert!(text.contains("\nExec=\"/usr/bin/keyloom-app\" --login\n"));
        assert_eq!(fs::read_dir(&a.dir).unwrap().count(), 1); // no temp file left
        a.set_enabled(false, Path::new(DEFAULT_APP_EXECUTABLE))
            .unwrap();
        assert!(!a.is_enabled() && !a.path().exists());
    }

    #[test]
    fn an_entry_turned_off_by_the_desktop_is_not_enabled() {
        let dir = tempfile::tempdir().unwrap();
        let a = Autostart::new(&paths(dir.path()));
        a.set_enabled(true, Path::new(DEFAULT_APP_EXECUTABLE))
            .unwrap();
        let text = fs::read_to_string(a.path()).unwrap();
        fs::write(
            a.path(),
            text.replace(
                "X-GNOME-Autostart-enabled=true",
                "X-GNOME-Autostart-enabled=false",
            ),
        )
        .unwrap();
        assert!(!a.is_enabled());
        fs::write(a.path(), text + "Hidden=true\n").unwrap();
        assert!(!a.is_enabled());
    }

    #[test]
    fn isolated_sessions_never_write_the_real_autostart_directory() {
        let p = Paths::from_env(|k| match k {
            "KEYLOOM_HOME" => Some(PathBuf::from("/tmp/k")),
            "XDG_CONFIG_HOME" => Some(PathBuf::from("/home/ada/.config")),
            _ => None,
        });
        assert_eq!(Autostart::new(&p).dir, PathBuf::from("/tmp/k/autostart"));
        let home = Paths::from_env(|k| (k == "HOME").then(|| PathBuf::from("/home/ada")));
        assert_eq!(
            Autostart::new(&home).dir,
            PathBuf::from("/home/ada/.config/autostart")
        );
    }

    #[test]
    fn exec_paths_are_quoted() {
        assert_eq!(quote_exec("/opt/Key loom/app"), "\"/opt/Key loom/app\"");
        assert_eq!(quote_exec("/a$b%c\"d"), "\"/a\\\\$b%%c\\\\\"d\"");
        assert_eq!(quote_exec("/a\\b"), "\"/a\\\\\\\\b\"");
    }
}
