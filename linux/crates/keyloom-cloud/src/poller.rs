//! A background thread that calls `tick` every `interval` until stopped (the transports' change-feed polling; macOS
//! uses a `DispatchSourceTimer`). Cloud providers offer no push without a public server, so this is inherent.

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

pub(crate) struct Poller {
    stop: Arc<(Mutex<bool>, Condvar)>,
}

impl Poller {
    /// `immediate`: one tick right away, then every `interval`.
    pub(crate) fn start(
        interval: Duration,
        immediate: bool,
        tick: impl Fn() + Send + 'static,
    ) -> std::io::Result<Poller> {
        let stop = Arc::new((Mutex::new(false), Condvar::new()));
        let flag = stop.clone();
        std::thread::Builder::new()
            .name("keyloom-cloud-poll".into())
            .spawn(move || {
                if immediate {
                    tick();
                }
                loop {
                    let deadline = Instant::now() + interval;
                    let (lock, cv) = &*flag;
                    let mut stopped = lock.lock().unwrap_or_else(|p| p.into_inner());
                    while !*stopped {
                        let now = Instant::now();
                        if now >= deadline {
                            break;
                        }
                        stopped = cv
                            .wait_timeout(stopped, deadline - now)
                            .unwrap_or_else(|p| p.into_inner())
                            .0;
                    }
                    if *stopped {
                        return;
                    }
                    drop(stopped);
                    tick();
                }
            })?;
        Ok(Poller { stop })
    }

    /// Signals the thread and returns at once: a tick in progress (an HTTP request) finishes on its own, and its
    /// callback is dropped by the owner before this is called.
    pub(crate) fn stop(self) {
        let (lock, cv) = &*self.stop;
        *lock.lock().unwrap_or_else(|p| p.into_inner()) = true;
        cv.notify_all();
    }
}
