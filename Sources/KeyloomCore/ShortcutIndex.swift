/// Immutable lookup snapshot. Rebuilt and swapped whole when snippets change, so readers never see a half-updated index.
///
/// Strategy: one hash lookup per distinct shortcut length (longest first). Distinct lengths are few (≤ 64),
/// so a keystroke costs at most a handful of lookups regardless of snippet count (see docs/development/benchmarks.md, matcher microbenchmark).
/// shortcut: bodies are held in memory (no I/O on match); switch to fetch-by-id if large libraries exceed the memory budget.
public struct ShortcutIndex: Sendable {
    /// Hard cap on shortcut length.
    public static let maxShortcutLength = 64

    public struct Entry: Sendable {
        public let shortcut: String
        public let expansion: String
        public let trigger: Trigger
        /// `expansion` is template source; the agent evaluates it off the keystroke path. Plain entries are typed as is.
        public let isTemplate: Bool
        public init(shortcut: String, expansion: String, trigger: Trigger = .immediate, isTemplate: Bool = false) {
            self.shortcut = shortcut; self.expansion = expansion; self.trigger = trigger; self.isTemplate = isTemplate
        }
    }

    public struct Match: Equatable, Sendable {
        public let shortcut: String
        public let expansion: String
        /// Characters to erase before inserting: the shortcut, plus the delimiter for delimiter-triggered snippets.
        public let deleteCount: Int
        /// Re-typed after the expansion (the delimiter that triggered it), empty for immediate snippets.
        public let trailing: String
        /// The expansion is template source and must be evaluated before anything is erased.
        public var isTemplate = false
    }

    private struct Body: Sendable {
        let text: String
        let isTemplate: Bool
    }

    private let immediate: [String: Body]
    private let delimited: [String: Body]
    /// Distinct shortcut lengths, longest first, grouped by the shortcut's last character: a keystroke probes only the
    /// lengths of shortcuts that can end in the character just typed, so it builds no strings for the rest (PERF-4).
    private let immediateLengths: [Character: [Int]]
    private let delimitedLengths: [Character: [Int]]
    public let longestShortcut: Int
    /// Entries dropped because they are invalid or duplicate a previous entry. Storage validates on write, so normally empty.
    /// Bodies are re-checked too: a row that bypassed write validation (edited or foreign database) must not be typed
    /// unbounded (S-02) or erase the shortcut for nothing.
    public let rejected: [String]

    public init(_ entries: [Entry]) {
        var imm: [String: Body] = [:], del: [String: Body] = [:], rejected: [String] = []
        for e in entries {
            if SnippetRules.shortcutProblem(e.shortcut) != nil || imm[e.shortcut] != nil || del[e.shortcut] != nil
                || e.expansion.isEmpty || SnippetRules.lengthProblem("content", e.expansion, characters: SnippetRules.maxContentLength,
                                                                   utf16: SnippetRules.maxContentUTF16) != nil {
                rejected.append(e.shortcut)
            } else if e.trigger == .immediate {
                imm[e.shortcut] = Body(text: e.expansion, isTemplate: e.isTemplate)
            } else {
                del[e.shortcut] = Body(text: e.expansion, isTemplate: e.isTemplate)
            }
        }
        immediate = imm; delimited = del; self.rejected = rejected
        func lengthsByLast(_ keys: Dictionary<String, Body>.Keys) -> [Character: [Int]] {
            Dictionary(grouping: keys.filter { !$0.isEmpty }, by: { $0.last! }).mapValues { Set($0.map(\.count)).sorted(by: >) }
        }
        immediateLengths = lengthsByLast(imm.keys)
        delimitedLengths = lengthsByLast(del.keys)
        longestShortcut = max(imm.keys.map(\.count).max() ?? 0, del.keys.map(\.count).max() ?? 0)
    }

    /// Convenience for immediate-only snippets.
    public init(_ shortcuts: [String: String]) {
        self.init(shortcuts.map { Entry(shortcut: $0.key, expansion: $0.value) })
    }

    public var count: Int { immediate.count + delimited.count }

    /// The current body of `shortcut`, nil if it isn't in the index. Lets a pending template result check that a reload
    /// didn't edit or remove the snippet it was evaluated from.
    public func body(for shortcut: String) -> String? { (immediate[shortcut] ?? delimited[shortcut])?.text }

    /// Buffer capacity that can hold the longest shortcut, its delimiter and the boundary character before it.
    public var bufferCapacity: Int { longestShortcut + 2 }

    /// Immediate snippets win over delimiter snippets on the same keystroke; within a kind, the longest shortcut wins.
    public func match(_ buffer: TypingBuffer) -> Match? {
        let n = buffer.count
        guard let last = buffer.last else { return nil }
        for length in immediateLengths[last] ?? [] where length <= n {
            let key = buffer.string(from: n - length, to: n)
            if let body = immediate[key] {
                return Match(shortcut: key, expansion: body.text, deleteCount: length, trailing: "", isTemplate: body.isTemplate)
            }
        }
        guard !delimitedLengths.isEmpty, n >= 2, SnippetRules.isDelimiter(last), let end = buffer.character(at: n - 2) else { return nil }
        for length in delimitedLengths[end] ?? [] where length + 1 <= n {
            let start = n - 1 - length
            if start > 0, let before = buffer.character(at: start - 1), before.isLetter || before.isNumber { continue }
            let key = buffer.string(from: start, to: n - 1)
            if let body = delimited[key] {
                return Match(shortcut: key, expansion: body.text, deleteCount: length + 1, trailing: String(last), isTemplate: body.isTemplate)
            }
        }
        return nil
    }
}

/// Bounded record of the characters typed since the last reset. Never persisted, never logged.
public struct TypingBuffer: Sendable {
    public let capacity: Int
    private var chars: [Character] = []

    public init(capacity: Int) {
        self.capacity = max(1, min(capacity, ShortcutIndex.maxShortcutLength + 2))
        chars.reserveCapacity(self.capacity + 1)
    }

    public var count: Int { chars.count }
    var last: Character? { chars.last }
    func character(at i: Int) -> Character? { chars.indices.contains(i) ? chars[i] : nil }

    public mutating func append(_ c: Character) {
        chars.append(c)
        if chars.count > capacity { chars[0] = " "; chars.removeFirst() } // overwrite before dropping (A-13)
    }

    public mutating func deleteLast() {
        guard !chars.isEmpty else { return }
        chars[chars.count - 1] = " " // overwrite before dropping (A-13)
        chars.removeLast()
    }
    /// Overwrites the typed characters before dropping them, so they don't linger in the reused storage (A-13).
    public mutating func reset() {
        for i in chars.indices { chars[i] = " " }
        chars.removeAll(keepingCapacity: true)
    }

    func string(from start: Int, to end: Int) -> String { String(chars[start..<end]) }
}

/// Splits text into pieces of at most `maxUTF16` code units without splitting a grapheme cluster
/// (CGEventKeyboardSetUnicodeString accepts at most 20 UTF-16 units per event).
public func unicodeChunks(_ text: String, maxUTF16: Int = 20) -> [String] {
    var chunks: [String] = []
    var current = ""
    var units = 0
    for ch in text {
        let n = ch.utf16.count
        if units + n > maxUTF16, !current.isEmpty {
            chunks.append(current)
            current = ""
            units = 0
        }
        current.append(ch) // a single cluster over the limit is sent alone rather than split
        units += n
    }
    if !current.isEmpty { chunks.append(current) }
    return chunks
}
