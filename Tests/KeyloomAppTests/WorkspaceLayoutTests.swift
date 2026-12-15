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

    @Test func narrowWindowReservesEditorWidthEvenWithAnInspectorPreference() {
        let layout = WorkspaceLayout(width: 760, prefersInspector: true)
        #expect(!layout.allowsInlineInspector)
        #expect(layout.sidebarMax >= WorkspaceLayout.sidebarMinimum)
        #expect(layout.listMax >= WorkspaceLayout.listMinimum)
        #expect(layout.width - layout.sidebarMax - layout.listMax - WorkspaceLayout.splitAllowance
                >= WorkspaceLayout.editorTarget)
    }

    @Test func inlineInspectorAndNavigationWidthsShareTheSameBudget() {
        for width in [WorkspaceLayout.inlineInspectorThreshold, 1120, 1280, 1600] {
            let layout = WorkspaceLayout(width: width, prefersInspector: true)
            #expect(layout.allowsInlineInspector)
            #expect(layout.inspectorMax >= WorkspaceLayout.inspectorIdeal)
            #expect(layout.inspectorMax <= 360)
            #expect(width - layout.sidebarMax - layout.listMax - layout.inspectorMax - WorkspaceLayout.splitAllowance
                    >= WorkspaceLayout.editorTarget)
        }
    }

    @Test func closingAnInlineInspectorReleasesItsWidthBudget() {
        let open = WorkspaceLayout(width: 1120, prefersInspector: true)
        let closed = WorkspaceLayout(width: 1120, prefersInspector: false)
        #expect(open.allowsInlineInspector == closed.allowsInlineInspector)
        #expect(closed.sidebarMax > open.sidebarMax)
        #expect(closed.listMax > open.listMax)
    }

    /// `@AppStorage("library.sort")` persists the raw value: renaming a case would silently reset users' choice.
    @Test func sortMenuOptionsArePersistedByStableNames() {
        #expect(SnippetSort.allCases.map(\.rawValue) == ["nameAscending", "nameDescending", "shortcutAscending",
                                                         "shortcutDescending", "recentlyModified", "recentlyCreated"])
        #expect(SnippetSort.allCases.map(\.title) == ["Name A–Z", "Name Z–A", "Shortcut A–Z", "Shortcut Z–A",
                                                      "Recently Modified", "Recently Created"])
    }
}
