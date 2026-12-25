import Foundation
import KeyloomCore
import KeyloomStorage
import KeyloomTemplates

/// Draft of one snippet. Validation, conflicts, template compilation and previews come from Core/Templates, against the
/// library's current data, so the editor shows the same verdict the store will give on save.
@MainActor @Observable
public final class EditorModel {
    public private(set) var isNew: Bool
    public private(set) var original: Snippet
    public var draft: Snippet
    /// The edited snippet's id (draft.id changes only when a snippet deleted elsewhere becomes a new one on save).
    /// Unobserved, so selection and view identity don't depend on the draft and an editor keystroke doesn't re-render the whole window.
    @ObservationIgnored public private(set) var snippetID: UUID
    public var saveError: String?
    /// Preview with live values (real clipboard, real randomness) instead of samples; set only by an explicit user action.
    public var livePreview = false
    /// A duplicate is already unsaved work before its initial fields are edited.
    private var isDuplicate = false
    /// The last compile of `draft.content`. The editor asks for the error, fields, references and trial form several
    /// times per update; one entry, replaced whenever the text changes.
    @ObservationIgnored private var compileCache: (source: String, result: Result<CompiledTemplate, Error>)?

    private func compiled() -> Result<CompiledTemplate, Error> {
        if let cache = compileCache, cache.source == draft.content { return cache.result }
        let result = Result { try TemplateCompiler.compile(draft.content) }
        compileCache = (draft.content, result)
        return result
    }

    public init(snippet: Snippet, isNew: Bool) {
        self.isNew = isNew
        original = snippet
        draft = snippet
        snippetID = snippet.id
    }

    public static func newSnippet(folderID: UUID?, trigger: Trigger) -> EditorModel {
        EditorModel(snippet: Snippet(name: "", shortcut: "", content: "", folderID: folderID, trigger: trigger), isNew: true)
    }

    /// An unsaved copy: same content and folder, new identity, no shortcut. The user must choose one, because any
    /// automatic variant of an immediate shortcut (e.g. "/sig2") would conflict with the original.
    public static func duplicate(of s: Snippet) -> EditorModel {
        let copy = Snippet(name: s.name + " copy", shortcut: "", content: s.content, description: s.description,
                           folderID: s.folderID, isTemplate: s.isTemplate, trigger: s.trigger, enabled: s.enabled)
        let model = EditorModel(snippet: copy, isNew: true)
        model.isDuplicate = true
        return model
    }

    public var isDirty: Bool { canRevert || (isNew && isDuplicate) }
    public var canRevert: Bool { draft != original }

    /// Trimmed name (blank: the shortcut); blank description stored as nil. The folder is referenced by id.
    public var normalized: Snippet {
        var s = draft
        s.name = s.name.trimmingCharacters(in: .whitespacesAndNewlines)
        if s.name.isEmpty { s.name = s.shortcut }
        s.folder = nil
        s.description = s.description.flatMap { $0.isEmpty ? nil : $0 }
        return s
    }

    public var templateError: String? {
        guard draft.isTemplate, case .failure(let error) = compiled() else { return nil }
        return (error as? TemplateError)?.located(in: draft.content) ?? String(describing: error)
    }

    public var validationMessage: String? {
        do { try SnippetRules.validate(normalized) } catch { return UserMessage.text(for: error) }
        return templateError
    }

    public func conflictMessage(among snippets: [Snippet]) -> String? {
        conflictMessage(table: SnippetRules.ShortcutTable(snippets.filter { $0.id != draft.id }), excluding: nil)
    }

    /// Same verdict as `conflictMessage(among: library.snippets)`, from the library's per-revision shortcut table.
    public func conflictMessage(in library: SnippetLibrary) -> String? {
        conflictMessage(table: library.shortcutTable, excluding: library.snippet(draft.id).map { ($0.shortcut, $0.trigger) })
    }

    private func conflictMessage(table: SnippetRules.ShortcutTable, excluding: (shortcut: String, trigger: Trigger)?) -> String? {
        let s = normalized
        guard SnippetRules.shortcutProblem(s.shortcut) == nil else { return nil }
        return SnippetRules.conflicts(for: s.shortcut, trigger: s.trigger, in: table, excluding: excluding).first?.description
    }

    /// Template references to snippets that don't exist (a warning: they may be created later; expansion fails until then).
    public func missingReferences(among snippets: [Snippet]) -> [String] {
        missingReferences(known: SnippetRules.ShortcutTable(snippets).counts)
    }

    public func missingReferences(in library: SnippetLibrary) -> [String] {
        missingReferences(known: library.shortcutTable.counts)
    }

    private func missingReferences(known: [String: Int]) -> [String] {
        guard draft.isTemplate, case .success(let t) = compiled() else { return [] }
        return t.snippetReferences.filter { known[$0] == nil }.sorted()
    }

    public var plainPreview: ExpansionPreview? { draft.isTemplate ? nil : ExpansionPreview(normalized) }

    /// Template preview: sample values unless `livePreview`; counters are peeked, never incremented.
    public func templatePreview(in library: SnippetLibrary, clipboard: @escaping () -> String?) -> Result<TemplateOutput, TemplateError>? {
        guard draft.isTemplate else { return nil }
        // Reuses the editor's compile of the draft instead of compiling it again for every preview.
        switch compiled() {
        case .failure(let error): return .failure(TemplatePreview.templateError(error))
        case .success(let template):
            return TemplatePreview.evaluate(template, shortcut: normalized.shortcut, snippets: library.snippets,
                                            variables: library.variables, peekCounter: library.peekCounter,
                                            mode: livePreview ? .live(clipboard: clipboard) : .sample)
        }
    }

    /// Fields the template declares (for the editor's Fields panel); empty for plain text or a template that doesn't compile.
    public var fields: [TemplateField] {
        guard draft.isTemplate, case .success(let t) = compiled() else { return [] }
        return t.fields
    }

    /// "Try form": the same form the agent would show, with nothing sent anywhere and no counters or variables changed.
    public func trialForm(in library: SnippetLibrary) -> FormSession? {
        guard draft.isTemplate, case .success(let t) = compiled(), t.isInteractive else { return nil }
        return FormSession(id: "trial", shortcut: normalized.shortcut, title: normalized.name, templateSource: draft.content,
                           fields: t.fields, expiresAt: .distantFuture,
                           sources: PreviewSources(snippets: library.snippets, variables: library.variables, peek: library.peekCounter))
    }

    public func canSave(among snippets: [Snippet]) -> Bool {
        isDirty && validationMessage == nil && conflictMessage(among: snippets) == nil
    }

    public func canSave(in library: SnippetLibrary) -> Bool {
        isDirty && validationMessage == nil && conflictMessage(in: library) == nil
    }

    /// Returns true on success. A revision conflict (edited elsewhere meanwhile) is reported, not overwritten.
    @discardableResult
    public func save(in library: SnippetLibrary) -> Bool {
        do {
            let saved = try library.save(normalized, isNew: isNew)
            original = saved
            draft = saved
            isNew = false
            saveError = nil
            return true
        } catch StoreError.notFound where !isNew {
            // Deleted elsewhere (CLI, sync, restore): keep the work as a new snippet. A new id, because the tombstone keeps the old one.
            let copy = Snippet(name: draft.name, shortcut: draft.shortcut, content: draft.content, description: draft.description,
                               folderID: draft.folderID, isTemplate: draft.isTemplate, trigger: draft.trigger, enabled: draft.enabled)
            original = copy
            draft = copy
            snippetID = copy.id
            isNew = true
            isDuplicate = true // unsaved work, so it stays dirty and savable
            saveError = "This snippet was deleted elsewhere. Save again to recreate it with your changes."
        } catch {
            saveError = UserMessage.text(for: error) // a revision conflict says "changed elsewhere … Revert"
        }
        return false
    }

    /// After this window itself changed the edited snippet (move, enable/disable, folder deleted) while the draft has
    /// unsaved edits: take the stored version and keep the user's edits on the fields they changed, so saving doesn't
    /// report a revision conflict for our own write. Never used for changes made elsewhere (those must conflict).
    public func rebase(onto current: Snippet) {
        guard !isNew, current.id == draft.id else { return }
        var merged = current
        func keep<T: Equatable>(_ k: WritableKeyPath<Snippet, T>) { if draft[keyPath: k] != original[keyPath: k] { merged[keyPath: k] = draft[keyPath: k] } }
        keep(\.name); keep(\.shortcut); keep(\.content); keep(\.description); keep(\.folderID)
        keep(\.isTemplate); keep(\.trigger); keep(\.enabled)
        original = current
        draft = merged
    }

    /// This window deleted folder `id`; the picker can't show it. A new or edited draft leaves it. A clean editor of a
    /// stored snippet is left untouched, so it stays clean and reloads the stored (now unfiled) version.
    public func folderDeleted(_ id: UUID) {
        if isNew, original.folderID == id { original.folderID = nil }
        if draft.folderID == id, isNew || isDirty { draft.folderID = nil }
    }

    public func revert(from library: SnippetLibrary) {
        if !isNew, let current = library.snippet(draft.id) { original = current }
        draft = original
        saveError = nil
    }
}

/// Side-effect-free template evaluation for the editor. Sample mode never reads the clipboard and uses fixed choices;
/// live mode reads the clipboard through the closure given (an explicit user action). Counters are only peeked.
public enum TemplatePreview {
    public enum Mode {
        case sample
        case live(clipboard: () -> String?)
    }

    public static let sampleClipboard = "‹clipboard text›"

    public static func evaluate(source: String, shortcut: String, snippets: [Snippet], variables: [String: String],
                                peekCounter: @escaping (String) -> Int, mode: Mode, now: Date = Date(),
                                fieldValues: [String: TemplateFieldValue] = [:]) -> Result<TemplateOutput, TemplateError> {
        let template: CompiledTemplate
        do { template = try TemplateCompiler.compile(source) } catch { return .failure(templateError(error)) }
        return evaluate(template, shortcut: shortcut, snippets: snippets, variables: variables, peekCounter: peekCounter,
                        mode: mode, now: now, fieldValues: fieldValues)
    }

    /// The same evaluation for an already compiled template (the editor's cached compile of its draft).
    public static func evaluate(_ template: CompiledTemplate, shortcut: String, snippets: [Snippet], variables: [String: String],
                                peekCounter: @escaping (String) -> Int, mode: Mode, now: Date = Date(),
                                fieldValues: [String: TemplateFieldValue] = [:]) -> Result<TemplateOutput, TemplateError> {
        let byShortcut = Dictionary(snippets.map { ($0.shortcut, $0) }, uniquingKeysWith: { a, _ in a })
        var context = TemplateContext(now: now, variables: variables, fieldValues: fieldValues)
        context.snippet = { name in
            guard let s = byShortcut[name] else { return nil }
            if !s.isTemplate { return .plain(s.content) }
            return (try? TemplateCompiler.compile(s.content)).map { .template($0) }
        }
        context.counter = { peekCounter($0) }
        switch mode {
        case .sample:
            context.clipboard = { sampleClipboard }
            context.randomIndex = { _ in 0 }
            context.uuid = { UUID(uuidString: "00000000-0000-0000-0000-000000000000")! }
        case .live(let clipboard):
            context.clipboard = clipboard
        }
        // Placeholders: fields without a value preview as ‹label› instead of failing validation.
        do { return .success(try TemplateEngine.evaluate(template, shortcut: shortcut, context: context, missingFields: .placeholder)) } catch {
            return .failure(templateError(error))
        }
    }

    static func templateError(_ error: Error) -> TemplateError {
        error as? TemplateError ?? TemplateError(String(describing: error))
    }
}
