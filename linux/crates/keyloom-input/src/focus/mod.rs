//! Which app has keyboard focus (DESIGN.md "Focused app"): per-app exclusions and terminal safety. App identity is
//! the Wayland `app_id` / X11 `WM_CLASS` class / KWin `resourceClass` (`org.gnome.Terminal`, `firefox`, `code`).
//! Backends: X11, wlroots foreign-toplevel (sway, Hyprland, river, labwc, Wayfire), KDE Plasma (KWin scripting).
//! GNOME on Wayland exposes nothing: [`UnknownFocus`] reports no app, so exclusions don't apply there.
//!
//! Every backend is event-driven or queried on demand (on a match), never polled.

#[cfg(target_os = "linux")]
mod kde;
#[cfg(target_os = "linux")]
mod wlr;
#[cfg(target_os = "linux")]
mod x11;

#[cfg(target_os = "linux")]
pub use kde::KdeFocus;
#[cfg(target_os = "linux")]
pub use wlr::WlrFocus;
#[cfg(target_os = "linux")]
pub use x11::X11Focus;

use std::path::Path;

/// The focused application.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FocusedApp {
    pub app_id: String,
    /// Owner process, when the backend knows it (X11 `_NET_WM_PID`).
    pub pid: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusBackend {
    X11,
    Wlroots,
    Kde,
    Unknown,
}

pub trait FocusProvider: Send + Sync {
    /// None when no window has focus or the backend can't tell.
    fn focused(&self) -> Option<FocusedApp>;
    fn backend(&self) -> FocusBackend;
}

/// GNOME Wayland and anything else without a usable protocol.
pub struct UnknownFocus;

impl FocusProvider for UnknownFocus {
    fn focused(&self) -> Option<FocusedApp> {
        None
    }
    fn backend(&self) -> FocusBackend {
        FocusBackend::Unknown
    }
}

/// Backends to try, in order, for a session. XWayland's `DISPLAY` is ignored on Wayland: it sees X clients only.
pub fn candidates(
    wayland_display: Option<&str>,
    display: Option<&str>,
    desktop: Option<&str>,
) -> Vec<FocusBackend> {
    let set = |v: Option<&str>| v.is_some_and(|s| !s.is_empty());
    let desktop = desktop.unwrap_or_default().to_ascii_uppercase();
    if set(wayland_display) {
        if desktop.split(':').any(|d| d == "GNOME") {
            vec![]
        } else if desktop.split(':').any(|d| d == "KDE") {
            vec![FocusBackend::Kde, FocusBackend::Wlroots]
        } else {
            vec![FocusBackend::Wlroots]
        }
    } else if set(display) {
        vec![FocusBackend::X11]
    } else {
        vec![]
    }
}

/// The first backend that connects for this process's session, else [`UnknownFocus`]. `runtime_dir` holds the KWin
/// script file.
pub fn connect(runtime_dir: &Path) -> Box<dyn FocusProvider> {
    let var = |k| std::env::var(k).ok();
    for backend in candidates(
        var("WAYLAND_DISPLAY").as_deref(),
        var("DISPLAY").as_deref(),
        var("XDG_CURRENT_DESKTOP").as_deref(),
    ) {
        match open(backend, runtime_dir) {
            Ok(p) => return p,
            Err(e) => log::info!("focus backend {backend:?} unavailable: {e}"),
        }
    }
    Box::new(UnknownFocus)
}

#[cfg(target_os = "linux")]
fn open(backend: FocusBackend, runtime_dir: &Path) -> std::io::Result<Box<dyn FocusProvider>> {
    Ok(match backend {
        FocusBackend::X11 => Box::new(X11Focus::connect()?),
        FocusBackend::Wlroots => Box::new(WlrFocus::connect()?),
        FocusBackend::Kde => Box::new(KdeFocus::connect(runtime_dir)?),
        FocusBackend::Unknown => Box::new(UnknownFocus),
    })
}

#[cfg(not(target_os = "linux"))]
fn open(_: FocusBackend, _: &Path) -> std::io::Result<Box<dyn FocusProvider>> {
    Err(crate::unsupported("focus detection"))
}

/// `WM_CLASS` is two NUL-terminated strings, instance then class; the class (`Firefox`, `Gnome-terminal`) identifies
/// the app. A lone instance string is used when the class is missing.
pub fn parse_wm_class(bytes: &[u8]) -> Option<String> {
    let mut parts = bytes
        .split(|&b| b == 0)
        .map(|p| String::from_utf8_lossy(p).into_owned());
    let instance = parts.next().filter(|s| !s.is_empty());
    parts.next().filter(|s| !s.is_empty()).or(instance)
}

/// The KWin script: reports the active window's `resourceClass` to our D-Bus object on every activation and once at
/// load. Plasma 6 names are `windowActivated`/`activeWindow`, Plasma 5 `clientActivated`/`activeClient`.
pub fn kde_script(bus_name: &str, path: &str, interface: &str) -> String {
    format!(
        r#"function report(w) {{ callDBus("{bus_name}", "{path}", "{interface}", "Activated", w ? String(w.resourceClass) : ""); }}
if (workspace.windowActivated) {{ workspace.windowActivated.connect(report); report(workspace.activeWindow); }}
else {{ workspace.clientActivated.connect(report); report(workspace.activeClient); }}
"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use FocusBackend::*;

    #[test]
    fn backend_choice_per_session() {
        assert_eq!(candidates(None, Some(":0"), Some("GNOME")), [X11]);
        assert_eq!(candidates(None, Some(":0"), Some("XFCE")), [X11]);
        assert_eq!(
            candidates(Some("wayland-0"), Some(":0"), Some("ubuntu:GNOME")),
            []
        );
        assert_eq!(
            candidates(Some("wayland-0"), Some(":1"), Some("KDE")),
            [Kde, Wlroots]
        );
        assert_eq!(candidates(Some("wayland-1"), None, Some("sway")), [Wlroots]);
        assert_eq!(
            candidates(Some("wayland-1"), None, Some("Hyprland")),
            [Wlroots]
        );
        assert_eq!(candidates(Some("wayland-1"), None, None), [Wlroots]);
        assert_eq!(candidates(Some(""), Some(""), None), []);
        assert_eq!(candidates(None, None, Some("KDE")), []);
    }

    #[test]
    fn wm_class_prefers_the_class() {
        assert_eq!(
            parse_wm_class(b"navigator\0Firefox\0").as_deref(),
            Some("Firefox")
        );
        assert_eq!(
            parse_wm_class(b"gnome-terminal-server\0Gnome-terminal\0").as_deref(),
            Some("Gnome-terminal")
        );
        assert_eq!(parse_wm_class(b"xterm\0").as_deref(), Some("xterm"));
        assert_eq!(parse_wm_class(b"xterm").as_deref(), Some("xterm"));
        assert_eq!(parse_wm_class(b"\0Code\0").as_deref(), Some("Code"));
        assert_eq!(parse_wm_class(b""), None);
        assert_eq!(parse_wm_class(b"\0\0"), None);
    }

    #[test]
    fn kde_script_reports_to_our_object_on_both_plasma_versions() {
        let s = kde_script(":1.42", "/io/github/x/Focus", "io.github.x.Focus");
        assert!(s.contains(
            r#"callDBus(":1.42", "/io/github/x/Focus", "io.github.x.Focus", "Activated""#
        ));
        assert!(s.contains("workspace.windowActivated.connect(report)"));
        assert!(s.contains("workspace.clientActivated.connect(report)"));
        assert!(s.contains("resourceClass"));
    }

    #[test]
    fn unknown_reports_nothing() {
        assert_eq!(UnknownFocus.focused(), None);
        assert_eq!(UnknownFocus.backend(), Unknown);
    }
}
