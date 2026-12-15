import Foundation
import Testing
@testable import KeyloomAppModel
import KeyloomCore
import KeyloomStorage
import KeyloomTemplates

/// Memoised search, per-revision shortcut table and cached-compile previews: same results as the direct computations.
@MainActor @Suite struct LibraryPerformanceTests {
    let url = FileManager.default.temporaryDirectory.appendingPathComponent("keyloom-perf-\(UUID().uuidString)/keyloom.sqlite3")

    func library(_ seed: [Snippet]) throws -> SnippetLibrary {
        let store = try SnippetStore(url: url)
        for s in seed { try store.insert(s) }
        store.close()
        let lib = SnippetLibrary(storeURL: url, notifies: false)
        lib.open()
        return lib
    }

    /// Writes behind the library's back (like the CLI), so only a reload can show it.
    func insertElsewhere(_ s: Snippet) throws {
        let store = try SnippetStore(url: url)
        try store.insert(s)
        store.close()
    }

    static let seed = [
        Snippet(name: "Invoice", shortcut: ";inv", content: "INV-{counter:inv}", isTemplate: true),
        Snippet(name: "Invoice note", shortcut: ";note", content: "Thanks for the invoice", trigger: .delimiter, enabled: false),
        Snippet(name: "Address", shortcut: ";addr", content: "Café Straße 1", isTemplate: true),
        Snippet(name: "Email", shortcut: "/email", content: "me@example.com"),
        Snippet(name: "E", shortcut: "/e", content: "e", trigger: .delimiter), // immediate would conflict with /email
    ]

    @Test func termsMatchIsTheQueryMatch() {
        for query in ["", "  ", "invoice", "cafe strasse", "INV note", "zzz", "é", ";"] {
            let terms = query.split(whereSeparator: \.isWhitespace)
            for s in Self.seed { #expect(SnippetFilter.matches(s, terms: terms) == SnippetFilter.matches(s, query: query)) }
        }
    }

    @Test func visibleEqualsDirectFilterAndFollowsEveryInput() throws {
        let lib = try library(Self.seed)
        func direct() -> [Snippet] { lib.snippets.filter { lib.sidebar.includes($0) && SnippetFilter.matches($0, query: lib.query) } }
        for sidebar: SidebarItem in [.all, .enabled, .disabled, .templates, .unfiled] {
            lib.sidebar = sidebar
            for query in ["", "invoice", "cafe", "/e"] {
                lib.query = query
                #expect(lib.visible == direct())
                #expect(lib.visible == direct()) // cached answer
            }
        }
        lib.sidebar = .all; lib.query = "new"
        #expect(lib.visible.isEmpty)
        try insertElsewhere(Snippet(name: "New one", shortcut: ";new", content: "x"))
        #expect(lib.visible.isEmpty)                       // not reloaded yet: unchanged
        let before = lib.revision
        lib.reload()
        #expect(lib.revision != before)
        #expect(lib.visible.map(\.shortcut) == [";new"])   // reload invalidates
        lib.close()
        #expect(lib.visible.isEmpty)                       // close invalidates
    }

    @Test func shortcutTableIsRebuiltOnReload() throws {
        let lib = try library(Self.seed)
        #expect(lib.shortcutTable.counts[";new"] == nil)
        try insertElsewhere(Snippet(name: "New", shortcut: ";new", content: "x"))
        lib.reload()
        #expect(lib.shortcutTable.counts[";new"] == 1)
        #expect(lib.shortcutTable.immediate["/email"] == 1 && lib.shortcutTable.immediate["/e"] == nil && lib.shortcutTable.immediate[";note"] == nil)
    }

    @Test func libraryConflictsAgreeWithSnippetListConflicts() throws {
        let lib = try library(Self.seed)
        // Editing a stored snippet: its own stored entry isn't a duplicate, /e still fires inside /email.
        let stored = EditorModel(snippet: try #require(lib.snippets.first { $0.shortcut == "/e" }), isNew: false)
        let new = EditorModel.newSnippet(folderID: nil, trigger: .immediate)
        new.draft.content = "x"
        for editor in [stored, new] {
            for (shortcut, trigger) in [("/e", Trigger.immediate), ("/e", .delimiter), ("/email", .immediate), (";in", .immediate),
                                        ("inv", .delimiter), ("/x", .immediate), ("", .immediate), ("a b", .immediate)] {
                editor.draft.shortcut = shortcut; editor.draft.trigger = trigger
                let viaLibrary = editor.conflictMessage(in: lib), viaList = editor.conflictMessage(among: lib.snippets)
                #expect((viaLibrary == nil) == (viaList == nil), "\(shortcut) \(trigger)")
                #expect(editor.canSave(in: lib) == editor.canSave(among: lib.snippets))
            }
        }
        stored.draft.shortcut = "/e"; stored.draft.trigger = .immediate
        #expect(stored.conflictMessage(in: lib)?.contains("/email") == true)
        new.draft.shortcut = "/email"
        #expect(new.conflictMessage(in: lib)?.contains("duplicate") == true)

        new.draft.isTemplate = true
        new.draft.content = "{snippet:/e} {snippet:/missing} {snippet:;inv}"
        #expect(new.missingReferences(in: lib) == ["/missing"])
        #expect(new.missingReferences(in: lib) == new.missingReferences(among: lib.snippets))
    }

    @Test func cachedCompilePreviewEqualsSourcePreview() throws {
        let lib = try library(Self.seed + [Snippet(name: "Sig", shortcut: ";sig", content: "Best, {var:name|me}", isTemplate: true)])
        let now = Date(timeIntervalSince1970: 1_700_000_000)
        let templates = ["Hi {clipboard} {random:a|b|c} {uuid}", "No {counter:inv|4} {snippet:;sig} {upper:{snippet:/e}}",
                         "{field:who|label=Who} {value:who}{cursor}!", "{date:yyyy-MM-dd} {if:{eq:a|a}|yes|no}", "{broken", "{nope}"]
        for source in templates {
            let compiled = Result { try TemplateCompiler.compile(source) }
            let viaSource = TemplatePreview.evaluate(source: source, shortcut: ";t", snippets: lib.snippets, variables: lib.variables,
                                                     peekCounter: lib.peekCounter, mode: .sample, now: now)
            if case .success(let t) = compiled {
                let viaTemplate = TemplatePreview.evaluate(t, shortcut: ";t", snippets: lib.snippets, variables: lib.variables,
                                                           peekCounter: lib.peekCounter, mode: .sample, now: now)
                #expect(String(describing: viaTemplate) == String(describing: viaSource), "\(source)")
            }
            // The editor's preview (cached compile) agrees with the source-based one where the clock doesn't matter.
            let editor = EditorModel.newSnippet(folderID: nil, trigger: .immediate)
            editor.draft.isTemplate = true; editor.draft.shortcut = ";t"; editor.draft.content = source
            if !source.contains("{date") {
                let viaEditor = try #require(editor.templatePreview(in: lib, clipboard: { "live" }))
                #expect(String(describing: viaEditor) == String(describing: viaSource), "\(source)")
            }
        }
        // Side-effect-free: peeking never advances the counter.
        #expect(lib.peekCounter("inv") == lib.peekCounter("inv"))
    }
}
