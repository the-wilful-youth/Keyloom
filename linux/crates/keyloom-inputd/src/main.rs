//! Privileged-minimal input daemon: the only process that reads keyboards (runs as system user keyloom).
//! DESIGN.md "keyloom-inputd". Never logs key codes or characters: connection events and counts only.

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    daemon::main()
}

#[cfg(not(target_os = "linux"))]
fn main() -> std::process::ExitCode {
    eprintln!("keyloom-inputd runs on Linux only");
    std::process::ExitCode::FAILURE
}

#[cfg(target_os = "linux")]
mod daemon {
    use keyloom_core::paths::INPUTD_SOCKET;
    use keyloom_input::devices::{self, Change, HotPlug, INPUT_DIR};
    use keyloom_input::logind;
    use keyloom_input::uinput::VirtualKeyboard;
    use keyloom_inputd::auth::{self, Peer};
    use keyloom_inputd::hub::Hub;
    use keyloom_inputd::serve::{self, HELLO_TIMEOUT, SharedWriter, Typer};
    use keyloom_ipc::inputd::Step;
    use std::collections::HashSet;
    use std::io;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::{Path, PathBuf};
    use std::process::ExitCode;
    use std::sync::atomic::{AtomicU16, AtomicU64, Ordering};
    use std::sync::{Arc, Mutex, MutexGuard};
    use std::thread;
    use std::time::Duration;

    type SharedHub = Arc<Mutex<Hub<SharedWriter>>>;

    fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
        m.lock().unwrap_or_else(|e| e.into_inner())
    }

    struct Keyboard(Mutex<VirtualKeyboard>);

    impl Typer for Keyboard {
        fn type_steps(&self, steps: &[Step], delay: Duration) -> io::Result<()> {
            lock(&self.0).send(steps, delay)
        }
    }

    const USAGE: &str = "usage: keyloom-inputd [--socket PATH]";

    fn socket_arg() -> Result<PathBuf, String> {
        let mut args = std::env::args().skip(1);
        let mut socket = PathBuf::from(INPUTD_SOCKET);
        while let Some(a) = args.next() {
            match a.as_str() {
                "--socket" => socket = args.next().map(PathBuf::from).ok_or(USAGE)?,
                "--version" => {
                    println!("keyloom-inputd {}", env!("CARGO_PKG_VERSION"));
                    std::process::exit(0);
                }
                _ => return Err(USAGE.into()),
            }
        }
        Ok(socket)
    }

    pub fn main() -> ExitCode {
        env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
        let socket = match socket_arg() {
            Ok(s) => s,
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::from(2);
            }
        };
        match run(&socket) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                log::error!("{e}");
                ExitCode::FAILURE
            }
        }
    }

    fn run(socket: &Path) -> io::Result<()> {
        let keyboard = Arc::new(Keyboard(Mutex::new(VirtualKeyboard::new().map_err(
            |e| {
                io::Error::new(
                    e.kind(),
                    format!("can't create the virtual keyboard (/dev/uinput): {e}"),
                )
            },
        )?)));
        let hub: SharedHub = Default::default();
        watch_sessions(hub.clone());
        watch_keyboards(hub.clone())?;
        listen(socket, hub, keyboard)
    }

    fn watch_sessions(hub: SharedHub) {
        thread::Builder::new()
            .name("logind".into())
            .spawn(move || {
                loop {
                    let r = logind::watch(|uid| {
                        let mut h = lock(&hub);
                        if h.active_uid() != uid {
                            log::info!("active seat0 user: {uid:?}");
                        }
                        h.set_active_uid(uid);
                    });
                    // Without logind nobody counts as active: events are dropped, typing refused.
                    lock(&hub).set_active_uid(None);
                    log::warn!("logind watch ended ({r:?}); retrying in 5 s");
                    thread::sleep(Duration::from_secs(5));
                }
            })
            .expect("spawn logind thread");
    }

    fn watch_keyboards(hub: SharedHub) -> io::Result<()> {
        let dir = Path::new(INPUT_DIR);
        let mut hotplug = HotPlug::new(dir)?;
        let opened: Arc<Mutex<HashSet<PathBuf>>> = Default::default();
        let next = Arc::new(AtomicU16::new(0));
        for path in devices::event_nodes(dir)? {
            open(&path, &hub, &opened, &next);
        }
        log::info!("{} keyboard(s) at start", lock(&opened).len());
        thread::Builder::new()
            .name("hotplug".into())
            .spawn(move || {
                loop {
                    match hotplug.wait() {
                        Ok(changes) => {
                            for c in changes {
                                if let Change::Added(path) = c {
                                    open(&path, &hub, &opened, &next);
                                }
                            }
                        }
                        Err(e) => {
                            log::error!("hot-plug watch failed: {e}");
                            return;
                        }
                    }
                }
            })?;
        Ok(())
    }

    /// Starts reading `path` if it is a keyboard not read yet. A node not yet readable (udev still setting its group)
    /// is retried on its IN_ATTRIB event.
    fn open(path: &Path, hub: &SharedHub, opened: &Arc<Mutex<HashSet<PathBuf>>>, next: &AtomicU16) {
        if lock(opened).contains(path) {
            return;
        }
        let mut device = match devices::open_keyboard(path) {
            Ok(Some(d)) => d,
            Ok(None) => return,
            Err(e) => {
                log::debug!("{}: {e}", path.display());
                return;
            }
        };
        lock(opened).insert(path.to_owned());
        let index = next.fetch_add(1, Ordering::Relaxed);
        log::info!(
            "keyboard {index}: {} ({})",
            device.name().unwrap_or("unnamed"),
            path.display()
        );
        let (hub, opened, path) = (hub.clone(), opened.clone(), path.to_owned());
        lock(&hub).devices_changed();
        let spawned = thread::Builder::new().name(format!("kbd{index}")).spawn({
            let path = path.clone();
            let opened = opened.clone();
            move || {
                let e = devices::read_keys(&mut device, |code, value| {
                    lock(&hub).key(code, value, index)
                });
                log::info!("keyboard {index} removed ({e})");
                lock(&opened).remove(&path);
                lock(&hub).devices_changed();
            }
        });
        if let Err(e) = spawned {
            log::error!("can't start reading keyboard {index}: {e}");
            lock(&opened).remove(&path);
        }
    }

    fn listen(socket: &Path, hub: SharedHub, keyboard: Arc<Keyboard>) -> io::Result<()> {
        match std::fs::remove_file(socket) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        let listener = UnixListener::bind(socket)?;
        // Anyone may connect; each connection is authenticated before any byte is sent.
        std::fs::set_permissions(socket, std::fs::Permissions::from_mode(0o666))?;
        log::info!("listening on {}", socket.display());
        // Resolved by name once: a group created later needs a restart (the package creates it before starting us).
        let agent_gid = auth::agent_gid();
        let dev = auth::dev_agent_gid();
        match (agent_gid, dev) {
            (Some(g), _) => log::info!("accepting the {} group (gid {g})", auth::AGENT_GROUP),
            (None, Some(g)) => log::warn!(
                "no {} group; accepting the development gid {g} only",
                auth::AGENT_GROUP
            ),
            (None, None) => log::error!(
                "no {} group: every connection will be refused",
                auth::AGENT_GROUP
            ),
        }
        let ids = AtomicU64::new(1);
        for stream in listener.incoming() {
            let stream = match stream {
                Ok(s) => s,
                Err(e) => {
                    log::warn!("accept failed: {e}");
                    continue;
                }
            };
            let id = ids.fetch_add(1, Ordering::Relaxed);
            let (hub, keyboard) = (hub.clone(), keyboard.clone());
            let r = thread::Builder::new()
                .name(format!("conn{id}"))
                .spawn(move || {
                    handle(stream, id, &hub, &*keyboard, agent_gid, dev);
                });
            if let Err(e) = r {
                log::warn!("can't serve connection {id}: {e}");
            }
        }
        Ok(())
    }

    fn handle(
        stream: UnixStream,
        id: u64,
        hub: &Mutex<Hub<SharedWriter>>,
        typer: &dyn Typer,
        agent_gid: Option<u32>,
        dev_gid: Option<u32>,
    ) {
        let cred = match rustix::net::sockopt::socket_peercred(&stream) {
            Ok(c) => c,
            Err(e) => {
                log::warn!("connection {id}: no peer credentials: {e}");
                return;
            }
        };
        let peer = Peer {
            pid: cred.pid.as_raw_nonzero().get(),
            uid: cred.uid.as_raw(),
            gid: cred.gid.as_raw(),
        };
        let active = lock(hub).active_uid();
        if let Err(r) = auth::authenticate(peer, agent_gid, dev_gid, active) {
            log::info!(
                "connection {id} from pid {} uid {} gid {} refused: {r}",
                peer.pid,
                peer.uid,
                peer.gid
            );
            return;
        }
        log::info!(
            "connection {id}: agent pid {} uid {} connected",
            peer.pid,
            peer.uid
        );
        let r = serve::serve(stream, peer.uid, id, hub, typer, HELLO_TIMEOUT);
        let h = lock(hub);
        log::info!(
            "connection {id} closed ({}); {} event(s) forwarded, {} dropped so far",
            r.err().map_or("normally".to_string(), |e| e.to_string()),
            h.forwarded,
            h.dropped
        );
    }
}
