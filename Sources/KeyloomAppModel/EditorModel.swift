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
    public var saveError: String?
    /// Preview with live values (real clipboard, real randomness) instead of samples; set only by an explicit user action.
    public var livePreview = false

    public init(snippet: Snippet, isNew: Bool) {
        self.isNew = isNew
        original = snippet
        draft = snippet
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
        model.original.content = "" // dirty from the start: leaving asks before discarding the copy
        return model
    }

    public var isDirty: Bool { draft != original }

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
        guard draft.isTemplate else { return nil }
        do { _ = try TemplateCompiler.compile(draft.content); return nil } catch let e as TemplateError {
            return e.located(in: draft.content)
        } catch { return String(describing: error) }
    }

    public var validationMessage: String? {
        do { try SnippetRules.validate(normalized) } catch { return UserMessage.text(for: error) }
        return templateError
    }

    public func conflictMessage(among snippets: [Snippet]) -> String? {
        let s = normalized
        guard SnippetRules.shortcutProblem(s.shortcut) == nil else { return nil }
        let others = snippets.filter { $0.id != s.id }.map { (shortcut: $0.shortcut, trigger: $0.trigger) }
        return SnippetRules.conflicts(in: others + [(s.shortcut, s.trigger)], focus: [s.shortcut]).first?.description
    }

    /// Template references to snippets that don't exist (a warning: they may be created later; expansion fails until then).
    public func missingReferences(among snippets: [Snippet]) -> [String] {
        guard draft.isTemplate, let t = try? TemplateCompiler.compile(draft.content) else { return [] }
        let known = Set(snippets.map(\.shortcut))
        return t.snippetReferences.subtracting(known).sorted()
    }

    public var plainPreview: ExpansionPreview? { draft.isTemplate ? nil : ExpansionPreview(normalized) }

    /// Template preview: sample values unless `livePreview`; counters are peeked, never incremented.
    public func templatePreview(in library: SnippetLibrary, clipboard: @escaping () -> String?) -> Result<TemplateOutput, TemplateError>? {
        guard draft.isTemplate else { return nil }
        return TemplatePreview.evaluate(source: draft.content, shortcut: normalized.shortcut, snippets: library.snippets,
                                        variables: library.variables, peekCounter: library.peekCounter,
                                        mode: livePreview ? .live(clipboard: clipboard) : .sample)
    }

    /// Fields the template declares (for the editor's Fields panel); empty for plain text or a template that doesn't compile.
    public var fields: [TemplateField] {
        guard draft.isTemplate, let t = try? TemplateCompiler.compile(draft.content) else { return [] }
        return t.fields
    }

    /// "Try form": the same form the agent would show, with nothing sent anywhere and no counters or variables changed.
    public func trialForm(in library: SnippetLibrary) -> FormSession? {
        guard draft.isTemplate, let t = try? TemplateCompiler.compile(draft.content), t.isInteractive else { return nil }
        return FormSession(id: "trial", shortcut: normalized.shortcut, title: normalized.name, templateSource: draft.content,
                           fields: t.fields, expiresAt: .distantFuture,
                           sources: PreviewSources(snippets: library.snippets, variables: library.variables, peek: library.peekCounter))
    }

    public func canSave(among snippets: [Snippet]) -> Bool {
        isDirty && validationMessage == nil && conflictMessage(among: snippets) == nil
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
        do { template = try TemplateCompiler.compile(source) } catch {
            return .failure(error as? TemplateError ?? TemplateError(String(describing: error)))
        }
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
            return .failure(error as? TemplateError ?? TemplateError(String(describing: error)))
        }
    }
}
