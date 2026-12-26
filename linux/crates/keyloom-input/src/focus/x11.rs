//! X11 focus: `_NET_ACTIVE_WINDOW` on the root window, then that window's `WM_CLASS` and `_NET_WM_PID`.
//! Queried on demand (a few round trips per match), no event subscription.

use super::{FocusBackend, FocusProvider, FocusedApp, parse_wm_class};
use std::io;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{Atom, AtomEnum, ConnectionExt, Window};
use x11rb::rust_connection::RustConnection;

pub struct X11Focus {
    conn: RustConnection,
    root: Window,
    net_active_window: Atom,
    net_wm_pid: Atom,
}

fn err(e: impl std::fmt::Display) -> io::Error {
    io::Error::other(format!("X11: {e}"))
}

impl X11Focus {
    pub fn connect() -> io::Result<Self> {
        let (conn, screen) = x11rb::connect(None).map_err(err)?;
        let root = conn.setup().roots[screen].root;
        let atom = |name: &[u8]| -> io::Result<Atom> {
            Ok(conn
                .intern_atom(false, name)
                .map_err(err)?
                .reply()
                .map_err(err)?
                .atom)
        };
        let net_active_window = atom(b"_NET_ACTIVE_WINDOW")?;
        let net_wm_pid = atom(b"_NET_WM_PID")?;
        Ok(X11Focus {
            conn,
            root,
            net_active_window,
            net_wm_pid,
        })
    }

    fn property(
        &self,
        window: Window,
        prop: Atom,
        ty: impl Into<Atom>,
        len: u32,
    ) -> Option<x11rb::protocol::xproto::GetPropertyReply> {
        self.conn
            .get_property(false, window, prop, ty, 0, len)
            .ok()?
            .reply()
            .ok()
    }
}

impl FocusProvider for X11Focus {
    fn focused(&self) -> Option<FocusedApp> {
        let window = self
            .property(self.root, self.net_active_window, AtomEnum::WINDOW, 1)?
            .value32()?
            .next()
            .filter(|&w| w != 0)?;
        let class = self.property(window, AtomEnum::WM_CLASS.into(), AtomEnum::STRING, 256)?;
        let app_id = parse_wm_class(&class.value)?;
        let pid = self
            .property(window, self.net_wm_pid, AtomEnum::CARDINAL, 1)
            .and_then(|r| r.value32()?.next());
        Some(FocusedApp { app_id, pid })
    }

    fn backend(&self) -> FocusBackend {
        FocusBackend::X11
    }
}
