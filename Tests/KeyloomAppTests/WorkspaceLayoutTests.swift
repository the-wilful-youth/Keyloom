import AppKit
import SwiftUI
import KeyloomAppModel
import Testing
@testable import KeyloomApp

@MainActor
@Suite struct WorkspaceLayoutTests {
    final class Box { var text = "" }

    @Test func searchFieldWritesTypingAndEscapeClears() {
        let box = Box()
        let coordinator = LibrarySearchField.Coordinator(text: Binding(get: { box.text }, set: { box.text = $0 }), focusRequest: 0)
        let field = NSSearchField()
        field.stringValue = "sig"
        coordinator.changed(field)
        #expect(box.text == "sig")

        let handled = coordinator.control(field, textView: NSTextView(), doCommandBy: #selector(NSResponder.cancelOperation(_:)))
        #expect(handled)
        #expect(field.stringValue.isEmpty)
        #expect(box.text.isEmpty)

        // Other commands (Return, arrows) keep their default handling.
        #expect(!coordinator.control(field, textView: NSTextView(), doCommandBy: #selector(NSResponder.insertNewline(_:))))
    }

    @Test func findKeepsCommandF() {
        #expect(KeyboardShortcut.find == KeyboardShortcut("f"))
    }

    /// `@AppStorage("library.sort")` persists the raw value: renaming a case would silently reset users' choice.
    @Test func sortMenuOptionsArePersistedByStableNames() {
        #expect(SnippetSort.allCases.map(\.rawValue) == ["nameAscending", "nameDescending", "shortcutAscending",
                                                         "shortcutDescending", "recentlyModified", "recentlyCreated"])
        #expect(SnippetSort.allCases.map(\.title) == ["Name A–Z", "Name Z–A", "Shortcut A–Z", "Shortcut Z–A",
                                                      "Recently Modified", "Recently Created"])
    }
}
