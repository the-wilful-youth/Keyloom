/// Multi-line text is never typed into a terminal. Keyloom inserts keystrokes, and a terminal turns each newline into
/// Return, so a shell runs every line as a command (seen with Terminal + zsh in the 2026-12-08 compatibility run).
/// Terminals wrap *pastes* in bracketed-paste markers when the foreground program asked for them, but not typed keys, and
/// Keyloom can't tell which program is in the foreground or whether it enabled bracketed paste (vim, `cat`, REPLs and
/// remote shells may not), so it refuses before erasing the shortcut. Single-line text still expands in terminals.
///
/// shortcut: known terminal apps by bundle ID. Terminals inside editors (VS Code, JetBrains) share the editor's bundle ID
/// and can't be told apart without the Accessibility grant the agent deliberately doesn't have; add apps here as reported.
public enum TerminalSafety {
    public static let terminalBundleIDs: Set<String> = [
        "com.apple.Terminal",
        "com.googlecode.iterm2",
        "net.kovidgoyal.kitty",
        "org.alacritty", "io.alacritty",
        "com.github.wez.wezterm",
        "dev.warp.Warp-Stable", "dev.warp.Warp",
        "com.mitchellh.ghostty",
        "co.zeit.hyper",
        "org.tabby",
        "com.raphaelamorim.rio",
    ]

    /// Whether `text` must not be typed into the app `bundleID`: a terminal, and the text has a line break.
    /// CR and LF are the characters a terminal sends as Return; other separators (U+2028) arrive as plain text.
    public static func blocks(_ text: String, inApp bundleID: String?) -> Bool {
        guard let bundleID, terminalBundleIDs.contains(bundleID) else { return false }
        return hasLineBreak(text)
    }

    public static func hasLineBreak(_ text: String) -> Bool { text.unicodeScalars.contains { $0 == "\n" || $0 == "\r" } }
}
