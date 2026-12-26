import Foundation
import KeyloomCore
import Testing
@testable import KeyloomAppModel

@MainActor
@Suite struct EditorRevertTests {
    @Test func confirmedRevertRestoresLatestSavedVersion() throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        let library = SnippetLibrary(storeURL: directory.appendingPathComponent("keyloom.sqlite3"), notifies: false)
        library.open()
        defer {
            library.close()
            try? FileManager.default.removeItem(at: directory)
        }

        let saved = try library.save(Snippet(name: "Signature", shortcut: ";sig", content: "Saved 📄"), isNew: true)
        let editor = EditorModel(snippet: saved, isNew: false)
        #expect(!editor.canRevert)
        editor.draft.content = "Draft ✏️"
        editor.draft.description = "Unsaved metadata"
        editor.saveError = "Changed elsewhere"
        var updated = saved
        updated.content = "Latest saved 📄"
        try library.save(updated, isNew: false)
        let latest = try #require(library.snippet(saved.id))
        #expect(latest.content == updated.content)

        #expect(editor.canRevert)
        editor.revert(from: library)
        #expect(editor.draft == latest)
        #expect(editor.saveError == nil)
        #expect(!editor.canRevert && !editor.isDirty)
        #expect(library.snippet(saved.id) == latest)
    }

    @Test func newAndDuplicateDraftsRevertToTheirStartingFields() {
        let library = SnippetLibrary(storeURL: URL(fileURLWithPath: "/dev/null/keyloom.sqlite3"), notifies: false)
        let source = Snippet(name: "Signature", shortcut: ";sig", content: "Copied 📄", isTemplate: true)
        let new = EditorModel.newSnippet(folderID: nil, trigger: .delimiter)
        let duplicate = EditorModel.duplicate(of: source)

        #expect(!new.isDirty && !new.canRevert)
        #expect(duplicate.isDirty && !duplicate.canRevert)
        for editor in [new, duplicate] {
            let initial = editor.draft
            editor.draft.shortcut = ";draft"
            editor.draft.content = "Edited ✏️"
            #expect(editor.canRevert)
            editor.revert(from: library)
            #expect(editor.draft == initial && editor.isNew && !editor.canRevert)
        }
        #expect(!new.isDirty && duplicate.isDirty)
        #expect(duplicate.draft.id != source.id && duplicate.draft.content == source.content)
        #expect(library.snippets.isEmpty)
    }
}
