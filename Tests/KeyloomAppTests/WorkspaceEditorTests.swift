import KeyloomCore
import SwiftUI
import Testing
@testable import KeyloomApp

@Suite @MainActor struct WorkspaceEditorTests {
    @Test func rowAccessibilityDescribesTheSnippet() {
        let plain = Snippet(name: "Signature", shortcut: ";sig", content: "Best\nAnn")
        #expect(SnippetRow.accessibilityLabel(for: plain) == "Signature, shortcut ;sig")
        #expect(SnippetRow.accessibilityValue(for: plain) == "Best Ann")
        let all = Snippet(name: "Invoice", shortcut: ";inv", content: "x", isTemplate: true, trigger: .delimiter, enabled: false)
        #expect(SnippetRow.accessibilityLabel(for: all)
                == "Invoice, shortcut ;inv, template, expands after a space or punctuation, disabled")
    }

    @Test func rowPreviewTransformsOnlyTheStart() {
        #expect(SnippetRow.preview("a\nb") == "a ⏎ b")
        let long = String(repeating: "x\n", count: 10_000)
        #expect(SnippetRow.preview(long).count < 700)
        #expect(SnippetRow.accessibilityValue(for: Snippet(name: "n", shortcut: "s", content: long)).count < 300)
    }

    @Test func titleFallsBackFromNameToShortcut() {
        #expect(SnippetEditor.title(name: "Signature", shortcut: ";sig") == "Signature")
        #expect(SnippetEditor.title(name: "  ", shortcut: ";sig") == ";sig")
        #expect(SnippetEditor.title(name: "", shortcut: "") == "New Snippet")
    }

    @Test func templateHelpKeepsEveryRowInInsertMenuGroups() {
        let titles = TemplateHelp.groups.map(\.title)
        #expect(titles == ["Date and time", "Clipboard and cursor", "Variables and counters", "Form fields",
                           "Conditions and calculations", "Text", "Other", "Snippets", "Escapes"])
        let rows = TemplateHelp.groups.flatMap(\.rows)
        #expect(rows.count == 22 && Set(rows.map(\.0)).count == 22)
        #expect(rows.contains { $0.0 == "\\{  \\}  \\|  \\\\" && $0.1 == "Literal brace, pipe or backslash" })
        // Every Insert-menu group title that names a purpose appears in the help too.
        for group in TemplateInsertions.groups.map(\.title) { #expect(titles.contains(group)) }
    }

    @Test func menuShortcutsUseIndicatorNotation() {
        #expect(KeyboardShortcutIndicator(shortcut: .newFolder).notation == "⇧⌘N")
        #expect(KeyboardShortcutIndicator(shortcut: .toggleInspector).notation == "⌥⌘I")
        #expect(KeyboardShortcutIndicator(shortcut: .save).notation == "⌘S")
    }
}
