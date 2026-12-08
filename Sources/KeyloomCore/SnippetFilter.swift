import Foundation

/// Search and preview helpers shared by the app (and usable by the CLI), so the UI holds no matching logic.
public enum SnippetFilter {
    /// Case- and diacritic-insensitive match of every whitespace-separated term against name, shortcut, description,
    /// content and folder. An empty query matches everything.
    public static func matches(_ s: Snippet, query: String) -> Bool {
        matches(s, terms: query.split(whereSeparator: \.isWhitespace))
    }

    /// `matches(_:query:)` with the query already split, so filtering a whole library splits it once.
    public static func matches(_ s: Snippet, terms: [Substring]) -> Bool {
        guard !terms.isEmpty else { return true }
        let fields = [s.name, s.shortcut, s.description ?? "", s.content, s.folder ?? ""]
        return terms.allSatisfy { term in fields.contains { $0.localizedStandardContains(term) } }
    }

    /// Folder names with their live-snippet counts, sorted case-insensitively. Snippets without a folder are not included.
    public static func folders(in snippets: [Snippet]) -> [(name: String, count: Int)] {
        Dictionary(grouping: snippets.compactMap(\.folder).filter { !$0.isEmpty }, by: { $0 })
            .map { (name: $0.key, count: $0.value.count) }
            .sorted { $0.name.localizedStandardCompare($1.name) == .orderedAscending }
    }
}

/// What the agent will do for a snippet, computed with the same matcher and chunking the agent uses.
public struct ExpansionPreview: Equatable, Sendable {
    /// What the user types to trigger it (delimiter snippets: shown with a trailing space as the example delimiter).
    public let typed: String
    public let backspaces: Int
    public let inserted: String
    /// Synthetic text events (each ≤ 20 UTF-16 units) after the backspaces.
    public let textEvents: Int

    public init?(_ s: Snippet, exampleDelimiter: Character = " ") {
        guard SnippetRules.shortcutProblem(s.shortcut) == nil, !s.content.isEmpty else { return nil }
        let index = ShortcutIndex([ShortcutIndex.Entry(shortcut: s.shortcut, expansion: s.content, trigger: s.trigger)])
        var engine = KeystrokeEngine(index: index)
        let typed = s.shortcut + (s.trigger == .delimiter ? String(exampleDelimiter) : "")
        var hit: ShortcutIndex.Match?
        _ = engine.type(" ") // word boundary before the shortcut
        for ch in typed { hit = engine.type(String(ch)) ?? hit }
        guard let hit else { return nil }
        self.typed = typed
        backspaces = hit.deleteCount
        inserted = hit.expansion + hit.trailing
        textEvents = unicodeChunks(inserted).count
    }
}
