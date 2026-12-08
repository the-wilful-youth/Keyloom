import SwiftUI
import Testing
@testable import KeyloomApp

@Suite
struct SupportingDialogsTests {
    @Test func recoveryCodeIsMaskedUntilRevealed() {
        let code = "ABCD-1234-wxyz"
        #expect(RecoveryCodeDisplay.masked(code) == "••••-••••-••••")
        #expect(RecoveryCodeDisplay.text(code, revealed: false) == "••••-••••-••••")
        #expect(RecoveryCodeDisplay.text(code, revealed: true) == code)
        #expect(!RecoveryCodeDisplay.accessibilityLabel(code, revealed: false).contains("ABCD"))
        #expect(RecoveryCodeDisplay.accessibilityLabel(code, revealed: true).contains(code))
    }

    @Test func countsUseSingularAndPlural() {
        #expect(ArchiveTransfer.counted(0, "snippet") == "0 snippets")
        #expect(ArchiveTransfer.counted(1, "snippet") == "1 snippet")
        #expect(ArchiveTransfer.counted(2, "folder") == "2 folders")
        #expect(ArchiveTransfer.counted(3, "entry", plural: "entries") == "3 entries")
    }

    @Test func bulletedListCapsItems() {
        #expect(ArchiveTransfer.bulleted("Notes:", ["a", "b"]) == "Notes:\n• a\n• b")
        #expect(ArchiveTransfer.bulleted("Warnings:", ["a", "b", "c"], limit: 2) == "Warnings:\n• a\n• b\n(+1 more)")
    }

    /// Compile-time check that the shared components keep their existing initialisers.
    @MainActor @Test func componentInitialisersStillCompile() {
        _ = InlineFeedback("Message", tone: .error)
        _ = InlineFeedback(message: "Message", tone: .warning) { Button("Retry") {} }
        _ = SectionHeading("Title")
        _ = SectionHeading("Title", description: "Detail")
        _ = SectionHeading(title: "Title") { Button("Add") {} }
        _ = EmptyState(title: "Empty", symbol: "tray") { Button("New") {} }
        _ = ShortcutLabel(shortcut: ";sig")
        _ = ShortcutLabel(shortcut: ";sig", state: .disabled)
        _ = SettingsRow(title: "Row") { Toggle("Row", isOn: .constant(true)) }
        _ = SettingsRow(title: "Row", description: "Detail") { Text("Value") }
        _ = KeyboardShortcutIndicator(shortcut: KeyboardShortcut("n", modifiers: .command))
        _ = CopyFeedbackButton(text: "secret")
        _ = CopyFeedbackButton(text: "secret", title: "Copy to Clipboard")
    }
}
