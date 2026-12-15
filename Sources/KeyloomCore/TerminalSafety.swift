/// Multi-line text is never typed into a terminal. Keyloom inserts keystrokes, and a terminal turns each newline into
/// Return, so a shell runs every line as a command (seen with Terminal + zsh in the 2026-12-08 compatibility run).
/// Terminals wrap *pastes* in bracketed-paste markers when the foreground program asked for them, but not typed keys, and
/// Keyloom can't tell which program is in the foreground or whether it enabled bracketed paste (vim, `cat`, REPLs and
/// remote shells may not), so it refuses before erasing the shortcut. Single-line text still expands in terminals.
/// Other C0 control characters (except Tab) are refused the same way: shells bind them to commands (`hasCommandCharacter`).
///
/// shortcut: known terminal apps by bundle ID. Terminals inside editors (VS Code, JetBrains) share the editor's bundle ID
/// and can't be told apart without the Accessibility grant the agent deliberately doesn't have. Users who run commands in
/// such an editor can opt it in (`additionalTerminalsKey`), which also blocks multi-line text in its editor panes.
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

    /// The agent's preference (`defaults write com.keyloom.agent AdditionalTerminalBundleIDs -array-add <bundle id>`):
    /// apps treated as terminals in addition to `terminalBundleIDs`.
    public static let additionalTerminalsKey = "AdditionalTerminalBundleIDs"

    /// Whether `text` must not be typed into the app `bundleID`: a terminal (built in or opted in), and the text has a
    /// line break or another control character (`hasCommandCharacter`).
    public static func blocks(_ text: String, inApp bundleID: String?, additionalTerminals: Set<String> = []) -> Bool {
        guard let bundleID, isTerminal(bundleID, additionalTerminals: additionalTerminals) else { return false }
        return hasCommandCharacter(text)
    }

    /// Bundle IDs compare case-insensitively and without whitespace, so a hand-typed opt-in such as
    /// "com.microsoft.vscode " still matches `com.microsoft.VSCode` (bundle IDs never contain whitespace).
    public static func isTerminal(_ bundleID: String, additionalTerminals: Set<String> = []) -> Bool {
        let id = normalized(bundleID)
        return !id.isEmpty && (builtIn.contains(id) || additionalTerminals.contains { normalized($0) == id })
    }

    private static let builtIn = Set(terminalBundleIDs.map(normalized))
    private static func normalized(_ s: String) -> String { String(s.lowercased().filter { !$0.isWhitespace }) }

    /// CR and LF are what a terminal sends as Return. Other C0 controls (except Tab) are refused too: shells bind them to
    /// commands (⌃O runs the line in bash and zsh, ⌃D, ⌃C, Esc sequences), and template output (clipboard, form values)
    /// can carry them. Separators such as U+2028 arrive as plain text.
    public static func hasCommandCharacter(_ text: String) -> Bool {
        text.unicodeScalars.contains { $0.value < 0x20 && $0 != "\t" }
    }
}
