//! The agent's outside world (port of SystemEvents.swift and the setup in main.swift): settings, layout detection,
//! change watches (inotify, `gsettings monitor`), app activation over D-Bus, signals and the setgid credential
//! handling. Everything is event-driven: blocking reads on threads of their own, nothing polls.

use crate::core::{Chord, ClipboardAccess, Event, Settings};
use keyloom_input::Rmlvo;
use std::io::{self, Read};
use std::path::Path;
use std::sync::mpsc::Sender;

/// `settings.json` is the app's; anything larger than this is ignored.
const SETTINGS_MAX_BYTES: u64 = 1 << 20;

/// The keys the agent reads from `settings.json`; anything malformed reads as defaults.
pub fn parse_settings(data: &[u8]) -> Settings {
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(data) else {
        return Settings::default();
    };
    Settings {
        keyboard_layout: v
            .get("keyboardLayout")
            .and_then(|l| l.as_str())
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_owned),
        additional_terminals: v
            .get(keyloom_core::terminal::ADDITIONAL_TERMINALS_KEY)
            .and_then(|a| a.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|s| s.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default(),
        pause_shortcut: v
            .get("pauseShortcut")
            .and_then(|a| a.as_str())
            .and_then(Chord::parse),
    }
}

pub fn read_settings(path: &Path) -> Settings {
    let mut data = Vec::new();
    match std::fs::File::open(path) {
        Ok(f) => {
            if f.take(SETTINGS_MAX_BYTES).read_to_end(&mut data).is_err() {
                return Settings::default();
            }
            parse_settings(&data)
        }
        Err(_) => Settings::default(),
    }
}

/// `de(nodeadkeys)` for the first (active) layout of an RMLVO list.
pub fn layout_name(r: &Rmlvo) -> String {
    let layout = r.layout.split(',').next().unwrap_or_default();
    match r.variant.split(',').next().filter(|v| !v.is_empty()) {
        Some(v) => format!("{layout}({v})"),
        None => layout.to_owned(),
    }
}

impl ClipboardAccess for keyloom_input::Clipboard {
    fn get(&self) -> Option<String> {
        keyloom_input::Clipboard::get(self).ok().flatten()
    }
    fn set(&self, text: &str) -> io::Result<()> {
        keyloom_input::Clipboard::set(self, text)
    }
}

/// SIGTERM, SIGINT and SIGHUP become [`Event::Shutdown`], handled between events: no expansion is cut off half-sent.
pub fn watch_signals(tx: Sender<Event>) -> io::Result<()> {
    use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
    let mut signals = signal_hook::iterator::Signals::new([SIGTERM, SIGINT, SIGHUP])?;
    std::thread::Builder::new()
        .name("signals".into())
        .spawn(move || {
            if signals.forever().next().is_some() {
                let _ = tx.send(Event::Shutdown);
            }
        })?;
    Ok(())
}

#[cfg(target_os = "linux")]
pub use linux::*;

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use crate::core::AppActivator;
    use crate::keyboard::{Keyboard, XkbKeyboard};
    use keyloom_core::paths::APP_ID;
    use keyloom_input::keymap::{Keymap, compose_locale};
    use keyloom_input::layout::{self, LayoutSource, RealSystem};
    use keyloom_ipc::agent::SHOW_FORMS_ACTION;
    use rustix::fs::inotify;
    use rustix::process::{Gid, getegid, getgid};
    use std::collections::HashMap;
    use std::ffi::OsStr;
    use std::io::BufRead;
    use std::mem::MaybeUninit;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::process::CommandExt;
    use std::path::PathBuf;
    use std::process::{Command, Stdio};

    // MARK: setgid credentials

    /// The installed agent is setgid `keyloom-agent`: keyloom-inputd accepts a connection whose effective gid, as
    /// captured at `connect()`, is that group. Child processes (clipboard tools, gsettings, setxkbmap, found through
    /// the user's PATH) must never inherit it, or any program on that PATH could connect to inputd as the agent. So
    /// the effective gid is dropped to the real gid at startup, before any thread exists (threads inherit it), and
    /// raised again only on the inputd thread around `connect()`: the saved set-group-ID keeps it reachable, and
    /// `execve` copies the (dropped) effective gid into a child's saved gid. Linux credentials are per thread; rustix
    /// changes only the calling thread's, which is exactly what is wanted here.
    /// Returns the agent gid when running setgid, None otherwise (development builds).
    pub fn drop_effective_gid() -> io::Result<Option<Gid>> {
        let (real, effective) = (getgid(), getegid());
        if real == effective {
            return Ok(None);
        }
        rustix::thread::set_thread_res_gid(None::<Gid>, real, None::<Gid>)?;
        Ok(Some(effective))
    }

    /// Runs `f` (a `connect()`) with the agent gid effective on this thread, then drops it again.
    pub fn with_agent_gid<T>(
        agent: Option<Gid>,
        f: impl FnOnce() -> io::Result<T>,
    ) -> io::Result<T> {
        let Some(gid) = agent else { return f() };
        rustix::thread::set_thread_res_gid(None::<Gid>, gid, None::<Gid>)?;
        let r = f();
        rustix::thread::set_thread_res_gid(None::<Gid>, getgid(), None::<Gid>)?;
        r
    }

    /// Whether this user owns the active, unlocked seat0 session, as inputd sees it (logind). False when logind
    /// can't be asked: inputd can't either, and refuses everyone until it can.
    pub fn session_is_active() -> bool {
        zbus::blocking::Connection::system()
            .and_then(|c| keyloom_input::logind::active_uid(&c))
            .is_ok_and(|uid| uid == Some(rustix::process::getuid().as_raw()))
    }

    /// For commands the agent spawns itself: the real gid, explicitly (belt and braces on top of the drop above).
    pub fn unprivileged(cmd: &mut Command) -> &mut Command {
        cmd.gid(getgid().as_raw())
    }

    // MARK: layout

    fn source_name(s: LayoutSource) -> &'static str {
        match s {
            LayoutSource::Setting => "setting",
            LayoutSource::Gnome => "gnome",
            LayoutSource::Kde => "kde",
            LayoutSource::X11 => "x11",
            LayoutSource::Environment => "environment",
            LayoutSource::Default => "default",
        }
    }

    /// The detection chain (setting, GNOME, KDE, X11, environment, `us`) compiled with xkbcommon. A layout that
    /// doesn't compile falls back to `us`.
    pub fn detect_keyboard(setting: Option<&str>) -> Option<(Box<dyn Keyboard>, String)> {
        let (rmlvo, source) = layout::detect(setting, &RealSystem);
        let locale = compose_locale();
        let (keymap, rmlvo, source) = match Keymap::new(&rmlvo, &locale) {
            Ok(k) => (k, rmlvo, source_name(source).to_owned()),
            Err(e) => {
                log::warn!("{e}; using us");
                let d = Rmlvo::default();
                (Keymap::new(&d, &locale).ok()?, d, "default".to_owned())
            }
        };
        let name = layout_name(&rmlvo);
        Some((Box::new(XkbKeyboard::new(keymap, name)), source))
    }

    // MARK: change watches

    #[derive(Clone, Copy)]
    enum Watched {
        Store,
        Config,
    }

    /// inotify on the database directory (that file only) and on the files layout detection reads (`settings.json`,
    /// KDE's `kxkbrc`). A blocking read on its own thread; the agent debounces (150 ms).
    pub fn watch_files(
        database: &Path,
        settings: &Path,
        kxkbrc: Option<PathBuf>,
        tx: Sender<Event>,
    ) -> io::Result<()> {
        let fd = inotify::init(inotify::CreateFlags::CLOEXEC)?;
        let flags = inotify::WatchFlags::CLOSE_WRITE
            | inotify::WatchFlags::MOVED_TO
            | inotify::WatchFlags::CREATE
            | inotify::WatchFlags::DELETE
            | inotify::WatchFlags::MODIFY;
        // Several files may share a directory: every name per watch descriptor.
        let mut names: HashMap<i32, Vec<(Watched, std::ffi::OsString)>> = HashMap::new();
        let mut add = |file: &Path, kind: Watched| -> io::Result<()> {
            let (Some(dir), Some(name)) = (file.parent(), file.file_name()) else {
                return Ok(());
            };
            std::fs::create_dir_all(dir).ok();
            let wd = inotify::add_watch(&fd, dir, flags)?;
            names.entry(wd).or_default().push((kind, name.to_owned()));
            Ok(())
        };
        add(database, Watched::Store)?;
        if let Err(e) = add(settings, Watched::Config) {
            log::warn!("can't watch {}: {e}", settings.display());
        }
        if let Some(k) = kxkbrc {
            let _ = add(&k, Watched::Config);
        }
        std::thread::Builder::new()
            .name("inotify".into())
            .spawn(move || {
                let mut buf = [MaybeUninit::<u8>::uninit(); 4096];
                let mut reader = inotify::Reader::new(&fd, &mut buf);
                loop {
                    let event = match reader.next() {
                        Ok(e) => e,
                        Err(rustix::io::Errno::INTR) => continue,
                        Err(e) => {
                            log::error!("file watch failed: {e}");
                            return;
                        }
                    };
                    let Some(file) = event.file_name() else {
                        continue;
                    };
                    let file = OsStr::from_bytes(file.to_bytes());
                    let hit = names
                        .get(&event.wd())
                        .and_then(|ws| ws.iter().find(|(_, n)| n.as_os_str() == file).map(|w| w.0));
                    let ev = match hit {
                        Some(Watched::Store) => Event::StoreChanged,
                        Some(Watched::Config) => Event::ConfigChanged,
                        None => continue,
                    };
                    if tx.send(ev).is_err() {
                        return;
                    }
                }
            })?;
        Ok(())
    }

    /// GNOME: `gsettings monitor org.gnome.desktop.input-sources` prints a line per change (the user switched or
    /// edited input sources). One child for the agent's lifetime; it isn't restarted if it exits.
    pub fn watch_gsettings(tx: Sender<Event>) -> io::Result<()> {
        let mut child = unprivileged(
            Command::new("gsettings")
                .args(["monitor", "org.gnome.desktop.input-sources"])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null()),
        )
        .spawn()?;
        let out = child.stdout.take().ok_or(io::ErrorKind::BrokenPipe)?;
        std::thread::Builder::new()
            .name("gsettings".into())
            .spawn(move || {
                for line in io::BufReader::new(out).lines() {
                    if line.is_err() || tx.send(Event::ConfigChanged).is_err() {
                        break;
                    }
                }
                let _ = child.kill();
                let _ = child.wait();
            })?;
        Ok(())
    }

    // MARK: app activation

    /// `org.freedesktop.Application.ActivateAction("show-forms", [], {})` on the app's well-known name: D-Bus starts
    /// it if needed (its `.service` file), otherwise it raises itself. Runs on a short-lived thread: never blocks.
    pub struct DbusActivator;

    pub fn object_path(app_id: &str) -> String {
        format!("/{}", app_id.replace('.', "/").replace('-', "_"))
    }

    impl AppActivator for DbusActivator {
        fn activate(&self) {
            let r = std::thread::Builder::new()
                .name("activate".into())
                .spawn(|| {
                    let call = || -> zbus::Result<()> {
                        let conn = zbus::blocking::Connection::session()?;
                        let platform: HashMap<&str, zbus::zvariant::Value<'_>> = HashMap::new();
                        conn.call_method(
                            Some(APP_ID),
                            object_path(APP_ID).as_str(),
                            Some("org.freedesktop.Application"),
                            "ActivateAction",
                            &(
                                SHOW_FORMS_ACTION,
                                Vec::<zbus::zvariant::Value<'_>>::new(),
                                platform,
                            ),
                        )?;
                        Ok(())
                    };
                    if let Err(e) = call() {
                        log::warn!("couldn't activate Keyloom for a form: {e}");
                    }
                });
            if let Err(e) = r {
                log::warn!("couldn't activate Keyloom for a form: {e}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_parsing_is_tolerant() {
        let s = parse_settings(
            br#"{"keyboardLayout":" de(nodeadkeys) ","additionalTerminalAppIDs":["code",5,"Zed"],"other":1}"#,
        );
        assert_eq!(s.keyboard_layout.as_deref(), Some("de(nodeadkeys)"));
        assert_eq!(s.additional_terminals, ["code", "Zed"]);
        assert_eq!(
            parse_settings(br#"{"keyboardLayout":""}"#),
            Settings::default()
        );
        assert_eq!(parse_settings(b"not json"), Settings::default());
        assert_eq!(
            parse_settings(br#"{"pauseShortcut":"<Control><Alt>p"}"#).pause_shortcut,
            Some(Chord {
                mask: keyloom_core::KeyEffect::MASK_CONTROL | keyloom_core::KeyEffect::MASK_ALT,
                key: "p".into()
            })
        );
        for invalid in [r#"<Shift>p"#, "p", "<Control>", "<Hyper>p", "<Control>a b"] {
            let json = serde_json::json!({ "pauseShortcut": invalid }).to_string();
            assert_eq!(
                parse_settings(json.as_bytes()),
                Settings::default(),
                "{invalid}"
            );
        }
        assert_eq!(
            parse_settings(br#"{"keyboardLayout":7}"#),
            Settings::default()
        );
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            read_settings(&dir.path().join("missing.json")),
            Settings::default()
        );
    }

    #[test]
    fn layout_names() {
        let r = |l: &str, v: &str| Rmlvo {
            layout: l.into(),
            variant: v.into(),
            ..Rmlvo::default()
        };
        assert_eq!(layout_name(&r("us", "")), "us");
        assert_eq!(layout_name(&r("de,us", "nodeadkeys,")), "de(nodeadkeys)");
        assert_eq!(layout_name(&r("fr,de", ",nodeadkeys")), "fr");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn object_path_follows_gapplication() {
        assert_eq!(
            object_path("io.github.the_wilful_youth.Keyloom"),
            "/io/github/the_wilful_youth/Keyloom"
        );
        assert_eq!(object_path("org.example.my-app"), "/org/example/my_app");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn credentials_are_unchanged_when_not_setgid() {
        // Tests don't run setgid: nothing to drop, and the wrapper just runs the closure.
        assert_eq!(drop_effective_gid().unwrap(), None);
        assert_eq!(with_agent_gid(None, || Ok(5)).unwrap(), 5);
    }
}
