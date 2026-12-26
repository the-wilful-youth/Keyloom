//! wlroots compositors (sway, Hyprland, river, labwc, Wayfire): `zwlr_foreign_toplevel_manager_v1`. A background
//! thread blocks on the Wayland socket and keeps the `app_id` of the activated toplevel; `focused()` only reads it.

use super::{FocusBackend, FocusProvider, FocusedApp};
use std::collections::HashMap;
use std::io;
use std::sync::{Arc, Mutex};
use wayland_client::backend::ObjectId;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, event_created_child};
use wayland_protocols_wlr::foreign_toplevel::v1::client::zwlr_foreign_toplevel_handle_v1::{
    self as handle, ZwlrForeignToplevelHandleV1,
};
use wayland_protocols_wlr::foreign_toplevel::v1::client::zwlr_foreign_toplevel_manager_v1::{
    self as manager, ZwlrForeignToplevelManagerV1,
};

type Shared = Arc<Mutex<Option<String>>>;

pub struct WlrFocus {
    current: Shared,
}

#[derive(Default)]
struct Toplevel {
    app_id: String,
    activated: bool,
    pending_app_id: Option<String>,
    pending_activated: Option<bool>,
}

struct State {
    toplevels: HashMap<ObjectId, Toplevel>,
    current: Shared,
}

impl State {
    fn publish(&self) {
        let active = self
            .toplevels
            .values()
            .find(|t| t.activated && !t.app_id.is_empty())
            .map(|t| t.app_id.clone());
        *self.current.lock().unwrap_or_else(|e| e.into_inner()) = active;
    }
}

fn err(e: impl std::fmt::Display) -> io::Error {
    io::Error::other(format!("Wayland: {e}"))
}

impl WlrFocus {
    pub fn connect() -> io::Result<Self> {
        let conn = Connection::connect_to_env().map_err(err)?;
        let (globals, mut queue) = registry_queue_init::<State>(&conn).map_err(err)?;
        let _manager: ZwlrForeignToplevelManagerV1 = globals
            .bind(&queue.handle(), 1..=3, ())
            .map_err(|e| err(format!("no foreign-toplevel manager ({e})")))?;
        let current = Shared::default();
        let mut state = State {
            toplevels: HashMap::new(),
            current: current.clone(),
        };
        queue.roundtrip(&mut state).map_err(err)?;
        std::thread::Builder::new()
            .name("focus-wlr".into())
            .spawn(move || {
                let _conn = conn;
                loop {
                    if let Err(e) = queue.blocking_dispatch(&mut state) {
                        log::warn!("foreign-toplevel connection lost: {e}");
                        *state.current.lock().unwrap_or_else(|e| e.into_inner()) = None;
                        return;
                    }
                }
            })?;
        Ok(WlrFocus { current })
    }
}

impl FocusProvider for WlrFocus {
    fn focused(&self) -> Option<FocusedApp> {
        let app_id = self
            .current
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()?;
        Some(FocusedApp { app_id, pid: None })
    }
    fn backend(&self) -> FocusBackend {
        FocusBackend::Wlroots
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwlrForeignToplevelManagerV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ZwlrForeignToplevelManagerV1,
        event: manager::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let manager::Event::Toplevel { toplevel } = event {
            state.toplevels.insert(toplevel.id(), Toplevel::default());
        }
    }

    event_created_child!(State, ZwlrForeignToplevelManagerV1, [
        manager::EVT_TOPLEVEL_OPCODE => (ZwlrForeignToplevelHandleV1, ()),
    ]);
}

/// `state` is an array of native-endian u32 values; `activated` is 2.
fn is_activated(raw: &[u8]) -> bool {
    raw.chunks_exact(4)
        .any(|c| u32::from_ne_bytes([c[0], c[1], c[2], c[3]]) == handle::State::Activated as u32)
}

impl Dispatch<ZwlrForeignToplevelHandleV1, ()> for State {
    fn event(
        state: &mut Self,
        proxy: &ZwlrForeignToplevelHandleV1,
        event: handle::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let id = proxy.id();
        match event {
            handle::Event::AppId { app_id } => {
                state.toplevels.entry(id).or_default().pending_app_id = Some(app_id);
            }
            handle::Event::State { state: raw } => {
                state.toplevels.entry(id).or_default().pending_activated = Some(is_activated(&raw));
            }
            handle::Event::Done => {
                let t = state.toplevels.entry(id).or_default();
                if let Some(a) = t.pending_app_id.take() {
                    t.app_id = a;
                }
                if let Some(a) = t.pending_activated.take() {
                    t.activated = a;
                }
                state.publish();
            }
            handle::Event::Closed => {
                state.toplevels.remove(&id);
                proxy.destroy();
                state.publish();
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn activated_state_is_value_2() {
        let raw: Vec<u8> = [0u32, 2].iter().flat_map(|v| v.to_ne_bytes()).collect();
        assert!(super::is_activated(&raw));
        let raw: Vec<u8> = [0u32, 1, 3].iter().flat_map(|v| v.to_ne_bytes()).collect();
        assert!(!super::is_activated(&raw));
        assert!(!super::is_activated(&[2, 0, 0]));
    }
}
