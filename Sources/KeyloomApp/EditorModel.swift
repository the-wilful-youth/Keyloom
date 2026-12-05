import Foundation
import KeyloomCore
import KeyloomStorage

/// Draft of one snippet. Validation, conflicts and the preview come from KeyloomCore, against the library's current
/// snippets, so the editor shows the same verdict the store will give on save.
@MainActor @Observable
final class EditorModel {
    private(set) var isNew: Bool
    private(set) var original: Snippet
    var draft: Snippet
    var saveError: String?

    init(snippet: Snippet, isNew: Bool) {
        self.isNew = isNew
        original = snippet
        draft = snippet
    }

    static func newSnippet(folder: String?, trigger: Trigger) -> EditorModel {
        EditorModel(snippet: Snippet(name: "", shortcut: "", content: "", folder: folder, trigger: trigger), isNew: true)
    }

    /// An unsaved copy: same content, new identity, no shortcut. The user must choose one, because any automatic
    /// variant of an immediate shortcut (e.g. "/sig2") would conflict with the original.
    static func duplicate(of s: Snippet) -> EditorModel {
        let copy = Snippet(name: s.name + " copy", shortcut: "", content: s.content, description: s.description,
                           folder: s.folder, trigger: s.trigger, enabled: s.enabled)
        let model = EditorModel(snippet: copy, isNew: true)
        model.original.content = "" // dirty from the start: leaving asks before discarding the copy
        return model
    }

    var isDirty: Bool { draft != original }

    /// Trimmed name; blank description and folder stored as nil.
    var normalized: Snippet {
        var s = draft
        s.name = s.name.trimmingCharacters(in: .whitespacesAndNewlines)
        if s.name.isEmpty { s.name = s.shortcut }
        s.folder = s.folder?.trimmingCharacters(in: .whitespacesAndNewlines).nilIfEmpty
        s.description = s.description?.nilIfEmpty
        return s
    }

    var validationMessage: String? {
        do { try SnippetRules.validate(normalized); return nil } catch { return String(describing: error) }
    }

    func conflictMessage(among snippets: [Snippet]) -> String? {
        let s = normalized
        guard SnippetRules.shortcutProblem(s.shortcut) == nil else { return nil }
        let others = snippets.filter { $0.id != s.id }.map { (shortcut: $0.shortcut, trigger: $0.trigger) }
        return SnippetRules.conflicts(in: others + [(s.shortcut, s.trigger)], focus: [s.shortcut]).first?.description
    }

    var preview: ExpansionPreview? { ExpansionPreview(normalized) }

    func canSave(among snippets: [Snippet]) -> Bool {
        isDirty && validationMessage == nil && conflictMessage(among: snippets) == nil
    }

    /// Returns true on success. A revision conflict (edited elsewhere meanwhile) is reported, not overwritten.
    @discardableResult
    func save(in library: SnippetLibrary) -> Bool {
        do {
            let saved = try library.save(normalized, isNew: isNew)
            original = saved
            draft = saved
            isNew = false
            saveError = nil
            return true
        } catch StoreError.conflict(let m) where m.contains("changed elsewhere") {
            saveError = "This snippet was changed elsewhere (CLI or another window). Revert to load the current version."
        } catch {
            saveError = String(describing: error)
        }
        return false
    }

    func revert(from library: SnippetLibrary) {
        if !isNew, let current = library.snippet(draft.id) { original = current }
        draft = original
        saveError = nil
    }
}

extension String {
    var nilIfEmpty: String? { isEmpty ? nil : self }
}
