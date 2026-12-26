//! KDE Plasma (Wayland and X11): KWin's `queryWindowInfo` is interactive, so a one-line KWin script reports the
//! active window's `resourceClass` to a D-Bus object of ours on every activation. Calls from anyone but KWin are
//! ignored, so other session processes can't spoof the focused app.

use super::{FocusBackend, FocusProvider, FocusedApp, kde_script};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use zbus::blocking::{Connection, Proxy, fdo::DBusProxy};
use zbus::message::Header;

const KWIN: &str = "org.kde.KWin";
const OBJECT_PATH: &str = "/io/github/the_wilful_youth/Keyloom/Focus";
const INTERFACE: &str = "io.github.the_wilful_youth.Keyloom.Focus";
const PLUGIN: &str = "keyloom-focus";

type Shared = Arc<Mutex<Option<String>>>;

struct Receiver {
    current: Shared,
    kwin_owner: String,
}

#[zbus::interface(name = "io.github.the_wilful_youth.Keyloom.Focus")]
impl Receiver {
    fn activated(&self, #[zbus(header)] header: Header<'_>, resource_class: String) {
        if header.sender().map(|s| s.as_str()) != Some(self.kwin_owner.as_str()) {
            return;
        }
        *self.current.lock().unwrap_or_else(|e| e.into_inner()) =
            Some(resource_class).filter(|c| !c.is_empty());
    }
}

pub struct KdeFocus {
    conn: Connection,
    current: Shared,
    script: PathBuf,
}

fn err(e: impl std::fmt::Display) -> io::Error {
    io::Error::other(format!("KWin: {e}"))
}

impl KdeFocus {
    pub fn connect(runtime_dir: &Path) -> io::Result<Self> {
        let conn = Connection::session().map_err(err)?;
        let kwin_owner = DBusProxy::new(&conn)
            .map_err(err)?
            .get_name_owner(KWIN.try_into().map_err(err)?)
            .map_err(err)?
            .to_string();
        let current = Shared::default();
        conn.object_server()
            .at(
                OBJECT_PATH,
                Receiver {
                    current: current.clone(),
                    kwin_owner,
                },
            )
            .map_err(err)?;
        let unique = conn
            .unique_name()
            .ok_or_else(|| err("no unique bus name"))?
            .to_string();
        std::fs::create_dir_all(runtime_dir)?;
        let script = runtime_dir.join("kwin-focus.js");
        std::fs::write(&script, kde_script(&unique, OBJECT_PATH, INTERFACE))?;
        let me = KdeFocus {
            conn,
            current,
            script,
        };
        me.load()?;
        Ok(me)
    }

    fn scripting(&self) -> io::Result<Proxy<'_>> {
        Proxy::new(&self.conn, KWIN, "/Scripting", "org.kde.kwin.Scripting").map_err(err)
    }

    fn load(&self) -> io::Result<()> {
        let scripting = self.scripting()?;
        // A previous agent that crashed may have left its script loaded.
        let _: Result<bool, _> = scripting.call("unloadScript", &(PLUGIN,));
        let path = self.script.to_string_lossy().into_owned();
        let id: i32 = scripting.call("loadScript", &(path, PLUGIN)).map_err(err)?;
        // Plasma 6 path first, then Plasma 5.
        for object in [format!("/Scripting/Script{id}"), format!("/{id}")] {
            let ran = Proxy::new(&self.conn, KWIN, object, "org.kde.kwin.Script")
                .and_then(|p| p.call::<_, _, ()>("run", &()));
            if ran.is_ok() {
                return Ok(());
            }
        }
        Err(err("the focus script did not start"))
    }
}

impl Drop for KdeFocus {
    fn drop(&mut self) {
        if let Ok(s) = self.scripting() {
            let _: Result<bool, _> = s.call("unloadScript", &(PLUGIN,));
        }
        let _ = std::fs::remove_file(&self.script);
    }
}

impl FocusProvider for KdeFocus {
    fn focused(&self) -> Option<FocusedApp> {
        let app_id = self
            .current
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()?;
        Some(FocusedApp { app_id, pid: None })
    }
    fn backend(&self) -> FocusBackend {
        FocusBackend::Kde
    }
}
