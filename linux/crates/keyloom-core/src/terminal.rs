//! Multi-line text is never typed into a terminal: a terminal turns each newline into Return, so a shell runs every
//! line as a command. Port of `TerminalSafety.swift`, with the macOS bundle ids replaced by the Linux identities the
//! focus provider reports (Wayland `app_id`, X11 `WM_CLASS` instance or class). Single-line text still expands in
//! terminals; other C0 control characters (except Tab) are refused the same way (`has_command_character`).
//!
//! shortcut: known terminal apps by app id. Terminals inside editors (VS Code, JetBrains) share the editor's id; users
//! can opt such an editor in (`ADDITIONAL_TERMINALS_KEY`), which also blocks multi-line text in its editor panes.

use std::collections::HashSet;
use std::sync::LazyLock;

pub const TERMINAL_APP_IDS: &[&str] = &[
    "org.gnome.Terminal",
    "gnome-terminal",
    "gnome-terminal-server",
    "org.gnome.Console",
    "kgx",
    "org.gnome.Ptyxis",
    "org.gnome.Ptyxis.Devel",
    "ptyxis",
    "org.kde.konsole",
    "konsole",
    "org.kde.yakuake",
    "yakuake",
    "xterm",
    "uxterm",
    "Alacritty",
    "org.alacritty",
    "kitty",
    "net.kovidgoyal.kitty",
    "foot",
    "footclient",
    "org.wezfurlong.wezterm",
    "wezterm",
    "wezterm-gui",
    "com.gexperts.Tilix",
    "tilix",
    "terminator",
    "xfce4-terminal",
    "org.xfce.terminal",
    "com.mitchellh.ghostty",
    "ghostty",
    "io.elementary.terminal",
    "mate-terminal",
    "lxterminal",
    "qterminal",
    "sakura",
    "st",
    "st-256color",
    "urxvt",
    "rxvt",
    "termite",
    "guake",
    "tilda",
    "terminology",
    "cool-retro-term",
    "deepin-terminal",
    "contour",
    "com.raggesilver.BlackBox",
    "blackbox",
    "hyper",
    "tabby",
    "org.tabby",
    "rio",
    "com.raphaelamorim.rio",
    "dev.warp.Warp",
    "warp",
];

/// Settings key (`settings.json`) for apps treated as terminals in addition to `TERMINAL_APP_IDS`.
pub const ADDITIONAL_TERMINALS_KEY: &str = "additionalTerminalAppIDs";

static BUILT_IN: LazyLock<HashSet<String>> =
    LazyLock::new(|| TERMINAL_APP_IDS.iter().map(|s| normalized(s)).collect());

fn normalized(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect()
}

/// Whether `text` must not be typed into the app `app_id`: a terminal (built in or opted in), and the text has a line
/// break or another control character.
pub fn blocks<S: AsRef<str>>(text: &str, app_id: Option<&str>, additional_terminals: &[S]) -> bool {
    app_id.is_some_and(|id| is_terminal(id, additional_terminals)) && has_command_character(text)
}

/// App ids compare case-insensitively and without whitespace, so a hand-typed opt-in such as "Code " still matches
/// `code` (app ids never contain whitespace).
pub fn is_terminal<S: AsRef<str>>(app_id: &str, additional_terminals: &[S]) -> bool {
    let id = normalized(app_id);
    !id.is_empty()
        && (BUILT_IN.contains(&id)
            || additional_terminals
                .iter()
                .any(|t| normalized(t.as_ref()) == id))
}

/// CR and LF are what a terminal sends as Return. Other C0 controls (except Tab) are refused too: shells bind them to
/// commands (Ctrl+O runs the line in bash and zsh, Ctrl+D, Ctrl+C, Esc sequences). Separators such as U+2028 arrive
/// as plain text.
pub fn has_command_character(text: &str) -> bool {
    text.chars().any(|c| (c as u32) < 0x20 && c != '\t')
}
