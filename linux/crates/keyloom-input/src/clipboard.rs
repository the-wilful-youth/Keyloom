//! Clipboard access for the agent's paste path (DESIGN.md "Typing"), through whichever command-line tool exists:
//! `wl-copy`/`wl-paste` on Wayland, else `xclip` or `xsel` on X11 (also under XWayland). Text goes through pipes only,
//! never arguments or logs. Only plain text is saved and restored: an image on the clipboard is lost by a paste
//! expansion (documented limitation; the tools can't round-trip arbitrary MIME types cheaply).

use std::io::{self, Read, Write};
use std::path::Path;
use std::process::Stdio;
use std::thread;
use std::time::{Duration, Instant};

/// How long a clipboard tool may take before it is killed.
pub const TOOL_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardTool {
    WlClipboard,
    Xclip,
    Xsel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Clipboard {
    pub tool: ClipboardTool,
}

impl Clipboard {
    /// Picks a tool for the session. `has` says whether a program is on PATH.
    pub fn detect(wayland: bool, x11: bool, has: impl Fn(&str) -> bool) -> Option<Self> {
        let tool = if wayland && has("wl-copy") && has("wl-paste") {
            ClipboardTool::WlClipboard
        } else if x11 && has("xclip") {
            ClipboardTool::Xclip
        } else if x11 && has("xsel") {
            ClipboardTool::Xsel
        } else {
            return None;
        };
        Some(Clipboard { tool })
    }

    /// From this process's environment (`WAYLAND_DISPLAY`, `DISPLAY`, `PATH`).
    pub fn from_env() -> Option<Self> {
        let set = |k: &str| std::env::var_os(k).is_some_and(|v| !v.is_empty());
        let path = std::env::var_os("PATH").unwrap_or_default();
        Self::detect(set("WAYLAND_DISPLAY"), set("DISPLAY"), |p| {
            std::env::split_paths(&path).any(|d| is_executable(&d.join(p)))
        })
    }

    pub(crate) fn get_command(&self) -> (&'static str, &'static [&'static str]) {
        match self.tool {
            ClipboardTool::WlClipboard => ("wl-paste", &["--no-newline", "--type", "text"]),
            ClipboardTool::Xclip => ("xclip", &["-selection", "clipboard", "-out"]),
            ClipboardTool::Xsel => ("xsel", &["--clipboard", "--output"]),
        }
    }

    pub(crate) fn set_command(&self) -> (&'static str, &'static [&'static str]) {
        match self.tool {
            ClipboardTool::WlClipboard => ("wl-copy", &["--type", "text/plain;charset=utf-8"]),
            ClipboardTool::Xclip => ("xclip", &["-selection", "clipboard", "-in"]),
            ClipboardTool::Xsel => ("xsel", &["--clipboard", "--input"]),
        }
    }

    /// The clipboard's text; None when it is empty or holds no text.
    pub fn get(&self) -> io::Result<Option<String>> {
        let (program, args) = self.get_command();
        let (ok, out) = run(program, args, None, TOOL_TIMEOUT)?;
        Ok(ok.then(|| String::from_utf8(out).ok()).flatten())
    }

    /// Replaces the clipboard with `text`. The tools fork a background owner that serves the selection, so this
    /// returns as soon as the text is handed over.
    pub fn set(&self, text: &str) -> io::Result<()> {
        let (program, args) = self.set_command();
        match run(program, args, Some(text.as_bytes()), TOOL_TIMEOUT)? {
            (true, _) => Ok(()),
            (false, _) => Err(io::Error::other(format!("{program} failed"))),
        }
    }
}

fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    p.metadata()
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// Runs `program`, feeding `input` on stdin, and returns (success, stdout). Killed after `timeout`.
fn run(
    program: &str,
    args: &[&str],
    input: Option<&[u8]>,
    timeout: Duration,
) -> io::Result<(bool, Vec<u8>)> {
    let mut child = crate::tool_command(program)
        .args(args)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        // Setting: the forked selection owner must not hold our pipe open, so no stdout capture.
        .stdout(if input.is_some() {
            Stdio::null()
        } else {
            Stdio::piped()
        })
        .stderr(Stdio::null())
        .spawn()?;
    if let (Some(text), Some(mut stdin)) = (input, child.stdin.take()) {
        stdin.write_all(text)?; // dropped here: EOF
    }
    let reader = child.stdout.take().map(|mut out| {
        thread::spawn(move || {
            let mut v = Vec::new();
            let _ = out.read_to_end(&mut v);
            v
        })
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break s;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!("{program} timed out"),
            ));
        }
        thread::sleep(Duration::from_millis(5));
    };
    let out = reader
        .map(|h| h.join().unwrap_or_default())
        .unwrap_or_default();
    Ok((status.success(), out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detection_prefers_wayland_tools_then_xclip_then_xsel() {
        let all = |_: &str| true;
        let c = |w, x, has: &dyn Fn(&str) -> bool| Clipboard::detect(w, x, has).map(|c| c.tool);
        assert_eq!(c(true, true, &all), Some(ClipboardTool::WlClipboard));
        assert_eq!(c(false, true, &all), Some(ClipboardTool::Xclip));
        // XWayland: no wl-clipboard installed, xsel available.
        assert_eq!(c(true, true, &|p| p == "xsel"), Some(ClipboardTool::Xsel));
        // wl-copy without wl-paste can't restore: not usable.
        assert_eq!(c(true, false, &|p| p == "wl-copy"), None);
        assert_eq!(c(false, false, &all), None);
        assert_eq!(c(false, true, &|_| false), None);
    }

    #[test]
    fn commands_pass_text_through_pipes_only() {
        for tool in [
            ClipboardTool::WlClipboard,
            ClipboardTool::Xclip,
            ClipboardTool::Xsel,
        ] {
            let c = Clipboard { tool };
            assert!(c.set_command().1.len() <= 3);
            assert!(!c.get_command().0.is_empty());
        }
        assert_eq!(
            Clipboard {
                tool: ClipboardTool::Xclip
            }
            .get_command(),
            ("xclip", &["-selection", "clipboard", "-out"][..])
        );
    }

    #[test]
    fn run_feeds_stdin_captures_stdout_and_times_out() {
        let (ok, out) = run("cat", &[], None, TOOL_TIMEOUT).unwrap();
        assert!(ok && out.is_empty());
        let (ok, out) = run("sh", &["-c", "printf 'é\\n'"], None, TOOL_TIMEOUT).unwrap();
        assert!(ok);
        assert_eq!(out, "é\n".as_bytes());
        let (ok, _) = run(
            "sh",
            &["-c", "read x; test \"$x\" = hi"],
            Some(b"hi\n"),
            TOOL_TIMEOUT,
        )
        .unwrap();
        assert!(ok);
        assert!(!run("false", &[], None, TOOL_TIMEOUT).unwrap().0);
        let e = run("sleep", &["5"], None, Duration::from_millis(100)).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::TimedOut);
        assert!(run("/nonexistent/keyloom-tool", &[], None, TOOL_TIMEOUT).is_err());
    }
}
