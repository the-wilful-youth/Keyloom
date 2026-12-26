//! Per-user expansion agent: matching, templates and typing through keyloom-inputd (port of KeyloomAgent).
//! DESIGN.md "keyloom-agent". A `systemd --user` service; idles blocked in reads (inputd socket, agent socket,
//! inotify), with no timers and no open database connection. Never logs typed text, snippet content or values.

// The agent runs on Linux only; elsewhere its logic still builds and is tested, but nothing calls it.
#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

mod core;
mod inputd_client;
mod keyboard;
mod server;
mod snapshot;
mod system;
mod typing;

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    agent::main()
}

#[cfg(not(target_os = "linux"))]
fn main() -> std::process::ExitCode {
    eprintln!("keyloom-agent runs on Linux only");
    std::process::ExitCode::FAILURE
}

#[cfg(target_os = "linux")]
mod agent {
    use crate::core::{Agent, Config, Deps};
    use crate::{inputd_client, server, snapshot, system};
    use keyloom_core::paths::INPUTD_SOCKET;
    use keyloom_core::{AgentStateFile, AgentStatus, Paths, start_history};
    use keyloom_storage::{DatabaseMaintenanceLock, OpenMode, SnippetStore, TestIsolation};
    use std::os::unix::net::UnixStream;
    use std::path::PathBuf;
    use std::process::ExitCode;
    use std::sync::mpsc;

    const USAGE: &str = "usage: keyloom-agent [--diagnose] [--inputd-socket PATH] [--version]";
    const VERSION: &str = env!("CARGO_PKG_VERSION");

    fn say(s: &str) {
        eprintln!("keyloom-agent: {s}");
    }

    struct Args {
        diagnose: bool,
        inputd_socket: PathBuf,
    }

    fn args() -> Result<Args, String> {
        let mut a = Args {
            diagnose: false,
            inputd_socket: PathBuf::from(INPUTD_SOCKET),
        };
        let mut it = std::env::args().skip(1);
        while let Some(arg) = it.next() {
            match arg.as_str() {
                "--diagnose" => a.diagnose = true,
                // Harmless even though the binary is setgid: a fake "inputd" only feeds the caller its own keys.
                "--inputd-socket" => a.inputd_socket = it.next().map(PathBuf::from).ok_or(USAGE)?,
                "--version" => {
                    println!("keyloom-agent {VERSION}");
                    std::process::exit(0);
                }
                _ => return Err(USAGE.into()),
            }
        }
        Ok(a)
    }

    pub fn main() -> ExitCode {
        // First, before any thread exists: children must never inherit the setgid group (system.rs).
        let agent_gid = match system::drop_effective_gid() {
            Ok(g) => g,
            Err(e) => {
                say(&format!("can't drop the setgid group: {e}"));
                return ExitCode::FAILURE;
            }
        };
        env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
        let args = match args() {
            Ok(a) => a,
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::from(2);
            }
        };
        // Before anything opens a database: an invalid test-isolation marker stops the agent (fail closed, exit 78).
        TestIsolation::enforce("keyloom-agent");
        let paths = Paths::resolve();
        let db = SnippetStore::default_path();
        if args.diagnose {
            return diagnose(&paths, &db, &args.inputd_socket);
        }
        // Single instance, before anything can type: two agents would expand every shortcut twice. The lock lives
        // next to the real data even with KEYLOOM_HOME, so a test agent and the login agent exclude each other too.
        // Exit 0: systemd's Restart=on-failure doesn't restart it.
        let lock_path = DatabaseMaintenanceLock::agent_lock_path();
        let Some(_instance_lock) = DatabaseMaintenanceLock::try_hold_agent_lock(&lock_path) else {
            say("another keyloom-agent is already running; exiting.");
            return ExitCode::SUCCESS;
        };
        let state_file = paths.agent_state();
        {
            use std::os::unix::fs::DirBuilderExt;
            if let Err(e) = std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&paths.runtime)
            {
                say(&format!("can't create {}: {e}", paths.runtime.display()));
            }
        }
        // Bounded crash-loop guard for systemd starts only (systemd sets INVOCATION_ID): LIMIT starts within WINDOW
        // mean a crash loop, so exit 0 and stay stopped until the user starts it (which clears the history).
        if std::env::var_os("INVOCATION_ID").is_some() {
            let dir = lock_path.parent().map(PathBuf::from).unwrap_or_default();
            let (history_file, marker) = (dir.join("agent-starts"), dir.join("agent-crash-loop"));
            let previous = AgentStateFile::read(&history_file)
                .map(|d| start_history::parse(&String::from_utf8_lossy(&d)))
                .unwrap_or_default();
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0.0, |d| d.as_secs_f64());
            let (history, crash_loop) = start_history::record(&previous, now);
            AgentStateFile::write(&history_file, start_history::format(&history).as_bytes());
            if crash_loop {
                AgentStateFile::write(&marker, b"");
                log::error!(
                    "crash loop: {} starts within {} s; staying stopped",
                    start_history::LIMIT,
                    start_history::WINDOW as u64
                );
                say(
                    "crash loop detected; staying stopped until started again (Keyloom or `keyloom agent start`).",
                );
                AgentStatus {
                    crash_loop: true,
                    ..Default::default()
                }
                .publish(&state_file);
                return ExitCode::SUCCESS;
            }
            AgentStateFile::remove(&marker);
        }
        run(paths, db, args.inputd_socket, agent_gid)
    }

    fn run(
        paths: Paths,
        db: PathBuf,
        inputd_socket: PathBuf,
        agent_gid: Option<rustix::process::Gid>,
    ) -> ExitCode {
        let settings_path = paths.settings();
        let settings = system::read_settings(&settings_path);
        let Some((keyboard, layout_source)) =
            system::detect_keyboard(settings.keyboard_layout.as_deref())
        else {
            say("no usable XKB keymap (is xkeyboard-config installed?)");
            return ExitCode::FAILURE;
        };
        log::info!(
            "keyboard layout {} ({layout_source})",
            keyboard.layout_name()
        );
        let clipboard = keyloom_input::Clipboard::from_env();
        if clipboard.is_none() {
            log::warn!(
                "no clipboard tool (wl-clipboard, xclip or xsel): characters the layout can't type use Ctrl+Shift+U"
            );
        }
        let focus = keyloom_input::focus::connect(&paths.runtime);
        log::info!("focus backend: {:?}", focus.backend());

        let (tx, rx) = mpsc::channel();
        let link = inputd_client::Link::default();
        let paused_file = paths.data.join("agent-paused");
        let paused = AgentStateFile::exists(&paused_file);
        let config = Config {
            db_path: db.clone(),
            state_file: paths.agent_state(),
            paused_file,
            agent_version: VERSION.into(),
            settings: Box::new(move || system::read_settings(&settings_path)),
        };
        let deps = Deps {
            keyboard,
            layout_source,
            relayout: Box::new(system::detect_keyboard),
            focus,
            clipboard: clipboard.map(|c| Box::new(c) as Box<dyn crate::core::ClipboardAccess>),
            inputd: Box::new(link.clone()),
            activator: Box::new(system::DbusActivator),
        };
        let mut agent = Agent::new(config, deps, rx, tx.clone(), paused);
        agent.initial_load();
        agent.publish_status();

        if let Err(e) = system::watch_signals(tx.clone()) {
            log::warn!("no signal handling: {e}");
        }
        let kxkbrc = std::env::var("XDG_CURRENT_DESKTOP")
            .is_ok_and(|d| d.to_ascii_uppercase().contains("KDE"))
            .then(|| paths.config.parent().map(|c| c.join("kxkbrc")))
            .flatten();
        if let Err(e) = system::watch_files(&db, &paths.settings(), kxkbrc.clone(), tx.clone()) {
            log::warn!("no store change watch ({e}); reloads happen on request only");
        }
        if kxkbrc.is_none() {
            // gsettings is GNOME's (and Cinnamon's, Budgie's); elsewhere it simply finds nothing to report.
            if let Err(e) = system::watch_gsettings(tx.clone()) {
                log::debug!("no gsettings monitor: {e}");
            }
        }
        match server::bind(&paths.agent_socket()) {
            Ok(listener) => {
                if let Err(e) = server::spawn(
                    listener,
                    tx.clone(),
                    keyloom_ipc::agent::check_peer,
                    VERSION.into(),
                ) {
                    log::error!("agent socket: {e}");
                }
            }
            Err(e) => log::error!("can't listen on {}: {e}", paths.agent_socket().display()),
        }
        let connect = Box::new(move || {
            system::with_agent_gid(agent_gid, || UnixStream::connect(&inputd_socket))
        });
        let give_up = inputd_client::GiveUp {
            after: inputd_client::GIVE_UP_AFTER,
            session_active: Box::new(system::session_is_active),
        };
        if let Err(e) = inputd_client::spawn(connect, link, tx, give_up) {
            log::error!("can't start the keyloom-inputd connection: {e}");
            return ExitCode::FAILURE;
        }
        log::info!("agent running, {} snippet(s)", agent.snippet_count());

        let code = agent.run();
        // Not running any more; the app and CLI see it at once.
        AgentStatus::default().publish(&agent.config().state_file);
        let _ = std::fs::remove_file(paths.agent_socket());
        // Lets a client's `shutdown` reply leave the socket buffer before the process ends.
        std::thread::sleep(std::time::Duration::from_millis(50));
        ExitCode::from(code as u8)
    }

    /// `--diagnose`: a read-only report, no socket, no lock, no connection to inputd (a second authenticated
    /// connection would replace the running agent's). The store opens read-only: never created or migrated.
    fn diagnose(paths: &Paths, db: &std::path::Path, inputd: &std::path::Path) -> ExitCode {
        say(&format!(
            "[inputd] {} {}",
            inputd.display(),
            if inputd.exists() { "exists" } else { "missing" }
        ));
        let settings = system::read_settings(&paths.settings());
        match system::detect_keyboard(settings.keyboard_layout.as_deref()) {
            Some((k, source)) => say(&format!("[layout] {} ({source})", k.layout_name())),
            None => say("[layout] no usable XKB keymap"),
        }
        say(&format!(
            "[focus] {:?}",
            keyloom_input::focus::connect(&paths.runtime).backend()
        ));
        say(&format!(
            "[clipboard] {:?}",
            keyloom_input::Clipboard::from_env().map(|c| c.tool)
        ));
        match snapshot::load(db, OpenMode::ReadOnly, false) {
            Ok(s) => say(&format!(
                "[store] {}: {} enabled snippet(s)",
                db.display(),
                s.index.count()
            )),
            Err(e) => say(&format!("[store] {e}")),
        }
        match AgentStatus::load(&paths.agent_state()) {
            Some(s) => say(&format!("[agent] {s:?}")),
            None => say("[agent] no published status"),
        }
        ExitCode::SUCCESS
    }
}
