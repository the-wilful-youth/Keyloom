/// Immutable lookup snapshot. Rebuilt and swapped whole when snippets change, so readers never see a half-updated index.
///
/// Strategy: one hash lookup per distinct shortcut length (longest first). Distinct lengths are few (< 64),
/// so a keystroke costs at most a handful of lookups regardless of snippet count.
/// shortcut: holds expansion bodies in memory; Phase 2 stores snippet IDs and loads bodies from SQLite on match.
public struct ShortcutIndex: Sendable {
    /// Hard cap on shortcut length; also bounds the typing buffer.
    public static let maxShortcutLength = 64

    private let expansions: [String: String]
    private let lengthsLongestFirst: [Int]
    public let longestShortcut: Int

    /// Invalid entries (empty, over-long, or containing newlines) are dropped and returned in `rejected`.
    public init(_ shortcuts: [String: String]) {
        var valid: [String: String] = [:]
        var rejected: [String] = []
        for (shortcut, body) in shortcuts {
            let n = shortcut.count
            if n == 0 || n > Self.maxShortcutLength || shortcut.contains(where: \.isNewline) {
                rejected.append(shortcut)
            } else {
                valid[shortcut] = body
            }
        }
        expansions = valid
        lengthsLongestFirst = Set(valid.keys.map(\.count)).sorted(by: >)
        longestShortcut = lengthsLongestFirst.first ?? 0
        self.rejected = rejected
    }

    public let rejected: [String]

    public var count: Int { expansions.count }

    /// Returns the longest shortcut that the buffer ends with.
    public func match(_ buffer: TypingBuffer) -> (shortcut: String, expansion: String)? {
        for length in lengthsLongestFirst where length <= buffer.count {
            let key = buffer.suffix(length)
            if let body = expansions[key] { return (key, body) }
        }
        return nil
    }
}

/// Bounded record of the characters typed since the last reset. Never persisted, never logged.
public struct TypingBuffer: Sendable {
    public let capacity: Int
    private var chars: [Character] = []

    public init(capacity: Int) {
        self.capacity = max(1, min(capacity, ShortcutIndex.maxShortcutLength))
        chars.reserveCapacity(self.capacity + 1)
    }

    public var count: Int { chars.count }

    public mutating func append(_ c: Character) {
        chars.append(c)
        if chars.count > capacity { chars.removeFirst() }
    }

    public mutating func deleteLast() { _ = chars.popLast() }
    public mutating func reset() { chars.removeAll(keepingCapacity: true) }

    func suffix(_ n: Int) -> String { String(chars.suffix(n)) }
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
