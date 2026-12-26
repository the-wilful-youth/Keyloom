import KeyloomCore
import Testing

/// 2026-12-08: a multi-line snippet typed into Terminal submitted each line to zsh. Multi-line text is refused in
/// terminals; everything else is unchanged.
@Suite struct TerminalSafetyTests {
    @Test func multiLineIsRefusedInTerminals() {
        for id in ["com.apple.Terminal", "com.googlecode.iterm2", "net.kovidgoyal.kitty", "com.mitchellh.ghostty"] {
            #expect(TerminalSafety.blocks("line 1\nline 2", inApp: id))
            #expect(TerminalSafety.blocks("ls\r", inApp: id))          // CR is Return too
            #expect(TerminalSafety.blocks("a\r\nb", inApp: id))        // CRLF is one Character; still caught
            #expect(TerminalSafety.blocks("single line\n", inApp: id)) // a trailing newline would submit it
        }
    }

    @Test func singleLineStillExpandsInTerminals() {
        #expect(!TerminalSafety.blocks("git status --short", inApp: "com.apple.Terminal"))
        #expect(!TerminalSafety.blocks("café ☕️ 👩🏽‍💻\tend", inApp: "com.apple.Terminal"))
        #expect(!TerminalSafety.blocks("para\u{2029}graph", inApp: "com.apple.Terminal")) // not a Return
    }

    /// Template output (clipboard, form values) can carry C0 controls that a shell runs as commands (⌃O accepts the
    /// line in bash and zsh). Only CR/LF were refused before.
    @Test func controlCharactersAreRefusedInTerminals() {
        for c in ["\u{0F}", "\u{04}", "\u{03}", "\u{1B}[A", "\u{0B}", "\u{0C}", "\u{00}"] {
            #expect(TerminalSafety.blocks("rm -rf build" + c, inApp: "com.apple.Terminal"))
            #expect(!TerminalSafety.blocks("rm -rf build" + c, inApp: "com.apple.TextEdit"))
        }
        #expect(!TerminalSafety.blocks("a\tb\u{7F}\u{85}", inApp: "com.apple.Terminal")) // Tab, DEL, NEL: no command
    }

    @Test func otherAppsAreUnaffected() {
        #expect(!TerminalSafety.blocks("line 1\nline 2", inApp: "com.apple.TextEdit"))
        #expect(!TerminalSafety.blocks("line 1\nline 2", inApp: "com.microsoft.VSCode")) // editor (its terminal: known limit)
        #expect(!TerminalSafety.blocks("line 1\nline 2", inApp: nil))                     // unknown target
    }

    @Test func statusFlagRoundTrips() {
        let s = AgentStatus(pid: 7, running: true, multilineBlocked: true)
        #expect(s.state & 0xFFFF_FFFF == 1 | 64)
        #expect(AgentStatus(state: s.state).multilineBlocked)
        #expect(!AgentStatus(state: AgentStatus(pid: 7, running: true, secureInputActive: true).state).multilineBlocked)
    }
}
