//! Watcher state shared by the cloud transports: the change callback, a provider cursor and the poll thread.
//! `generation` changes on every start/stop, so a poll that started before a restart never writes its cursor back.

use std::sync::{Arc, Mutex, MutexGuard};

use crate::poller::Poller;

pub(crate) type Callback = Arc<dyn Fn() + Send + Sync>;

#[derive(Default)]
pub(crate) struct WatchState {
    pub(crate) poller: Option<Poller>,
    pub(crate) on_change: Option<Callback>,
    /// Google's page token or OneDrive's delta link.
    pub(crate) cursor: Option<String>,
    pub(crate) generation: u64,
}

#[derive(Default)]
pub(crate) struct Watch {
    state: Mutex<WatchState>,
    /// Serialises polls (macOS runs them on one serial queue).
    pub(crate) poll_lock: Mutex<()>,
}

impl Watch {
    pub(crate) fn state(&self) -> MutexGuard<'_, WatchState> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Stops the poll thread and forgets the callback and cursor.
    pub(crate) fn stop(&self) {
        let poller = {
            let mut s = self.state();
            s.generation += 1;
            s.on_change = None;
            s.cursor = None;
            s.poller.take()
        };
        if let Some(p) = poller {
            p.stop();
        }
    }

    /// The callback, cursor and generation of the current watcher, if one runs.
    pub(crate) fn current(&self) -> Option<(Callback, Option<String>, u64)> {
        let s = self.state();
        s.on_change
            .clone()
            .map(|c| (c, s.cursor.clone(), s.generation))
    }

    /// Stores a cursor unless the watcher was stopped or replaced meanwhile.
    pub(crate) fn set_cursor(&self, generation: u64, cursor: Option<String>) {
        let mut s = self.state();
        if s.generation == generation && s.on_change.is_some() {
            s.cursor = cursor;
        }
    }

    pub(crate) fn poll_guard(&self) -> MutexGuard<'_, ()> {
        self.poll_lock.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Keeps the poll thread of the watcher started at `generation`; stops it if that watcher is already gone.
    pub(crate) fn adopt(&self, generation: u64, poller: Poller) {
        let mut s = self.state();
        if s.generation == generation && s.on_change.is_some() {
            s.poller = Some(poller);
        } else {
            drop(s);
            poller.stop();
        }
    }
}
