//! Keyboards under `/dev/input` (evdev), listen-only: devices are never grabbed. Hot-plug through inotify on the
//! directory: a node appears (`IN_CREATE`) before udev hands it to the `input` group (`IN_ATTRIB`), so both count.

use crate::keys::{is_event_node, is_keyboard, on_other_seat};
use evdev::{Device, EventType, KeyCode};
use keyloom_ipc::inputd::KeyValue;
use rustix::fs::inotify;
use std::io;
use std::mem::MaybeUninit;
use std::os::fd::OwnedFd;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

pub const INPUT_DIR: &str = "/dev/input";

/// Opens `path` if it is a keyboard; `Ok(None)` for other input devices (mice, our own virtual keyboard) and for
/// keyboards udev assigned to a seat other than seat0.
pub fn open_keyboard(path: &Path) -> io::Result<Option<Device>> {
    let rdev = std::fs::metadata(path)?.rdev();
    let record = format!(
        "/run/udev/data/c{}:{}",
        rustix::fs::major(rdev),
        rustix::fs::minor(rdev)
    );
    // shortcut: a missing record counts as seat0 (no udev database, or udev hasn't written it yet during hot-plug);
    // watch /run/udev/data too if multi-seat hot-plug ever needs to be airtight.
    if on_other_seat(&std::fs::read_to_string(record).unwrap_or_default()) {
        return Ok(None);
    }
    let device = Device::open(path)?;
    let keyboard = is_keyboard(device.name(), |k| {
        device
            .supported_keys()
            .is_some_and(|keys| keys.contains(KeyCode(k)))
    });
    Ok(keyboard.then_some(device))
}

/// `event*` nodes of `dir`, sorted.
pub fn event_nodes(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_str().is_some_and(is_event_node))
        .map(|e| e.path())
        .collect();
    v.sort();
    Ok(v)
}

/// A device node appeared/changed or went away.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Added(PathBuf),
    Removed(PathBuf),
}

/// inotify watch on the input directory. Create it before the first scan so no device slips between the two.
pub struct HotPlug {
    fd: OwnedFd,
    dir: PathBuf,
    buf: Vec<MaybeUninit<u8>>,
}

impl HotPlug {
    pub fn new(dir: &Path) -> io::Result<Self> {
        let fd = inotify::init(inotify::CreateFlags::CLOEXEC)?;
        inotify::add_watch(
            &fd,
            dir,
            inotify::WatchFlags::CREATE | inotify::WatchFlags::ATTRIB | inotify::WatchFlags::DELETE,
        )?;
        Ok(HotPlug {
            fd,
            dir: dir.to_owned(),
            buf: vec![MaybeUninit::uninit(); 4096],
        })
    }

    /// Blocks until the directory changes; returns the `event*` changes of one read.
    pub fn wait(&mut self) -> io::Result<Vec<Change>> {
        let mut reader = inotify::Reader::new(&self.fd, &mut self.buf);
        let mut out = Vec::new();
        loop {
            let event = reader.next()?;
            if let Some(name) = event.file_name().and_then(|n| n.to_str().ok()) {
                if is_event_node(name) {
                    let path = self.dir.join(name);
                    out.push(if event.events().contains(inotify::ReadFlags::DELETE) {
                        Change::Removed(path)
                    } else {
                        Change::Added(path)
                    });
                }
            }
            if reader.is_buffer_empty() {
                return Ok(out);
            }
        }
    }
}

/// Reads key events from `device` until it fails (unplugged: `ENODEV`) and calls `on_key(code, value)` for each.
/// Blocks between events; SYN_DROPPED resynchronisation is done by evdev.
pub fn read_keys(device: &mut Device, mut on_key: impl FnMut(u16, KeyValue)) -> io::Error {
    loop {
        match device.fetch_events() {
            Ok(events) => {
                for e in events {
                    if e.event_type() == EventType::KEY {
                        if let Some(v) = KeyValue::from_raw(e.value()) {
                            on_key(e.code(), v);
                        }
                    }
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return e,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotplug_reports_event_nodes_only() {
        let dir = std::env::temp_dir().join(format!("keyloom-hotplug-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut h = HotPlug::new(&dir).unwrap();
        std::fs::write(dir.join("mouse0"), b"").unwrap();
        std::fs::write(dir.join("event7"), b"").unwrap();
        std::fs::remove_file(dir.join("event7")).unwrap();
        let mut seen = Vec::new();
        while !seen.contains(&Change::Removed(dir.join("event7"))) {
            seen.extend(h.wait().unwrap());
        }
        assert!(seen.contains(&Change::Added(dir.join("event7"))));
        assert!(
            seen.iter().all(
                |c| !matches!(c, Change::Added(p) | Change::Removed(p) if p.ends_with("mouse0"))
            )
        );
        assert_eq!(event_nodes(&dir).unwrap(), Vec::<PathBuf>::new());
        std::fs::write(dir.join("event2"), b"").unwrap();
        std::fs::write(dir.join("event10"), b"").unwrap();
        assert_eq!(
            event_nodes(&dir).unwrap(),
            [dir.join("event10"), dir.join("event2")]
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
