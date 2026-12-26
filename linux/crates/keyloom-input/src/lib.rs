//! Linux input layer: evdev reading, uinput typing, xkb keymaps, focused-window detection, clipboard tools.
//!
//! Kernel- and X/Wayland-specific parts exist on Linux only; elsewhere their constructors return
//! `ErrorKind::Unsupported` errors, so dependants still compile (and the portable logic is tested) on macOS.

pub mod clipboard;
pub mod focus;
pub mod keys;
pub mod layout;

#[cfg(target_os = "linux")]
pub mod devices;
#[cfg(target_os = "linux")]
pub mod keymap;
#[cfg(target_os = "linux")]
pub mod logind;
#[cfg(target_os = "linux")]
pub mod uinput;

#[cfg(not(target_os = "linux"))]
mod stubs;
#[cfg(not(target_os = "linux"))]
pub use stubs::{devices, keymap, uinput};

pub use clipboard::Clipboard;
pub use focus::{FocusBackend, FocusProvider, FocusedApp};
pub use layout::{LayoutSource, Rmlvo};

/// A `Command` for an external tool found through the user's PATH (clipboard tools, gsettings, setxkbmap).
///
/// The installed agent is setgid `keyloom-agent`, and keyloom-inputd trusts that effective gid, so no child may run
/// with it. The agent drops its effective gid to the real gid at startup, before any thread exists, and raises it only
/// briefly on its inputd thread around `connect()` (keyloom-agent `system::drop_effective_gid`). On top of that the
/// child is pinned to the real gid (`setgid` before `execve`, which also resets its saved gid), and debug builds
/// assert that the calling thread has dropped it.
pub(crate) fn tool_command(program: &str) -> std::process::Command {
    use std::os::unix::process::CommandExt;
    let real = rustix::process::getgid();
    debug_assert_eq!(
        rustix::process::getegid(),
        real,
        "external tools must not be spawned with the setgid group effective"
    );
    let mut cmd = std::process::Command::new(program);
    cmd.gid(real.as_raw());
    cmd
}

#[allow(dead_code)]
pub(crate) fn unsupported(what: &str) -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        format!("{what} is only available on Linux"),
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn tool_commands_run_with_the_real_gid() {
        let out = super::tool_command("id").arg("-g").output().unwrap();
        let gid: u32 = String::from_utf8(out.stdout)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert_eq!(gid, rustix::process::getgid().as_raw());
    }
}
