import Foundation

public enum Trigger: String, Codable, Sendable, CaseIterable {
    /// Expands as soon as the last character of the shortcut is typed.
    case immediate
    /// Expands when the shortcut is followed by a delimiter (space or punctuation) at a word boundary.
    case delimiter
}

public struct Snippet: Codable, Equatable, Sendable {
    public var id: UUID
    public var name: String
    public var shortcut: String
    public var content: String
    public var description: String?
    /// Folder name. Read: filled from the folder entity. Write: used to find or create a folder when `folderID` is nil
    /// (CLI `--folder`, archives); `folderID` wins when both are set.
    public var folder: String?
    /// Stable folder identity (schema v2). Local to one database, so archives carry `folder` (the name) instead.
    public var folderID: UUID?
    /// Template (docs/user-guide/templates.md) rather than plain text. Plain text never touches the template engine.
    public var isTemplate: Bool
    public var trigger: Trigger
    public var enabled: Bool
    public var createdAt: Date
    public var modifiedAt: Date
    /// Incremented on every change; basis for optimistic concurrency now and sync later.
    public var revision: Int

    public init(id: UUID = UUID(), name: String, shortcut: String, content: String, description: String? = nil,
                folder: String? = nil, folderID: UUID? = nil, isTemplate: Bool = false, trigger: Trigger = .immediate,
                enabled: Bool = true, createdAt: Date = Date(), modifiedAt: Date? = nil, revision: Int = 1) {
        self.id = id; self.name = name; self.shortcut = shortcut; self.content = content
        self.description = description; self.folder = folder; self.folderID = folderID; self.isTemplate = isTemplate
        self.trigger = trigger; self.enabled = enabled
        self.createdAt = createdAt; self.modifiedAt = modifiedAt ?? createdAt; self.revision = revision
    }

    private enum CodingKeys: String, CodingKey {
        case id, name, shortcut, content, description, folder, isTemplate, trigger, enabled, createdAt, modifiedAt, revision
    }

    /// Lenient for hand-written imports: only `shortcut` and `content` are required.
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let shortcut = try c.decode(String.self, forKey: .shortcut)
        let created = try c.decodeIfPresent(Date.self, forKey: .createdAt) ?? Date()
        self.init(id: try c.decodeIfPresent(UUID.self, forKey: .id) ?? UUID(),
                  name: try c.decodeIfPresent(String.self, forKey: .name) ?? shortcut,
                  shortcut: shortcut,
                  content: try c.decode(String.self, forKey: .content),
                  description: try c.decodeIfPresent(String.self, forKey: .description),
                  folder: try c.decodeIfPresent(String.self, forKey: .folder),
                  isTemplate: try c.decodeIfPresent(Bool.self, forKey: .isTemplate) ?? false,
                  trigger: try c.decodeIfPresent(Trigger.self, forKey: .trigger) ?? .immediate,
                  enabled: try c.decodeIfPresent(Bool.self, forKey: .enabled) ?? true,
                  createdAt: created,
                  modifiedAt: try c.decodeIfPresent(Date.self, forKey: .modifiedAt),
                  revision: try c.decodeIfPresent(Int.self, forKey: .revision) ?? 1)
    }
}

/// A folder (schema v2): a stable identity, so folders can be empty and renaming touches one row.
public struct Folder: Equatable, Hashable, Sendable, Identifiable {
    public var id: UUID
    public var name: String
    public var createdAt: Date
    public var modifiedAt: Date
    public var revision: Int

    public init(id: UUID = UUID(), name: String, createdAt: Date = Date(), modifiedAt: Date? = nil, revision: Int = 1) {
        self.id = id; self.name = name; self.createdAt = createdAt; self.modifiedAt = modifiedAt ?? createdAt; self.revision = revision
    }
}

public struct ValidationError: Error, Equatable, CustomStringConvertible {
    public let description: String
    public init(_ description: String) { self.description = description }
}

public enum SnippetRules {
    public static let maxContentLength = 20_000
    public static let maxNameLength = 200
    public static let maxFolderLength = 200
    public static let maxDescriptionLength = 1_000
    /// Second caps in UTF-16 units next to the character caps: one grapheme cluster can hold any number of combining
    /// scalars, so a character count alone bounds neither memory nor typed key events (security review S-02).
    public static let maxContentUTF16 = 80_000
    public static let maxNameUTF16 = 800
    public static let maxFolderUTF16 = 800
    public static let maxDescriptionUTF16 = 4_000

    /// nil if `text` fits both caps (UTF-16 checked first: it is O(1) for native strings and bounds the character count's cost).
    public static func lengthProblem(_ what: String, _ text: String, characters: Int, utf16: Int) -> String? {
        if text.utf16.count > utf16 { return "\(what) is longer than \(utf16) UTF-16 code units" }
        if text.count > characters { return "\(what) is longer than \(characters) characters" }
        return nil
    }

    /// nil if the shortcut is usable.
    public static func shortcutProblem(_ s: String) -> String? {
        if s.isEmpty { return "shortcut is empty" }
        if s.count > ShortcutIndex.maxShortcutLength { return "shortcut is longer than \(ShortcutIndex.maxShortcutLength) characters" }
        // Whitespace/control characters can't be matched reliably (Return/Tab reset the buffer; space is a delimiter).
        if s.unicodeScalars.contains(where: { $0.properties.isWhitespace || $0.properties.generalCategory == .control }) {
            return "shortcut contains whitespace or control characters"
        }
        return nil
    }

    /// nil if the folder name is usable (after trimming). Uniqueness (case-insensitive) is enforced by the store.
    public static func folderNameProblem(_ name: String) -> String? {
        let t = name.trimmingCharacters(in: .whitespacesAndNewlines)
        if t.isEmpty { return "folder name is empty" }
        if let p = lengthProblem("folder name", t, characters: maxFolderLength, utf16: maxFolderUTF16) { return p }
        if t.unicodeScalars.contains(where: { $0.properties.generalCategory == .control }) { return "folder name contains control characters" }
        return nil
    }

    public static func isDelimiter(_ c: Character) -> Bool {
        (c.isWhitespace && !c.isNewline) || c.isPunctuation
    }

    public static func validate(_ s: Snippet) throws {
        if let p = shortcutProblem(s.shortcut) { throw ValidationError(p) }
        if s.content.isEmpty { throw ValidationError("content is empty") }
        if let p = lengthProblem("content", s.content, characters: maxContentLength, utf16: maxContentUTF16) { throw ValidationError(p) }
        if let p = lengthProblem("name", s.name, characters: maxNameLength, utf16: maxNameUTF16) { throw ValidationError(p) }
        if s.name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty { throw ValidationError("name is empty") }
        if let f = s.folder, let p = lengthProblem("folder", f, characters: maxFolderLength, utf16: maxFolderUTF16) { throw ValidationError(p) }
        if let d = s.description, let p = lengthProblem("description", d, characters: maxDescriptionLength, utf16: maxDescriptionUTF16) {
            throw ValidationError(p)
        }
        if s.revision < 1 { throw ValidationError("revision must be ≥ 1") }
    }

    public struct Conflict: Equatable, CustomStringConvertible {
        public let shortcut: String
        public let other: String
        public let reason: String
        public var description: String { "\(shortcut) conflicts with \(other): \(reason)" }
    }

    /// Duplicate shortcuts, and immediate shortcuts that fire in the middle of typing another shortcut
    /// (making it untypable). Only conflicts involving a shortcut in `focus` are reported (nil = all).
    /// Cost: O(Σ len²) set lookups — ≤ 2,080 per shortcut — so a 100k import stays well under a second in release.
    public static func conflicts(in entries: [(shortcut: String, trigger: Trigger)], focus: Set<String>? = nil) -> [Conflict] {
        var result: [Conflict] = []
        var seen: Set<String> = []
        for e in entries where !seen.insert(e.shortcut).inserted {
            if focus?.contains(e.shortcut) ?? true { result.append(Conflict(shortcut: e.shortcut, other: e.shortcut, reason: "duplicate shortcut")) }
        }
        let immediates = Set(entries.lazy.filter { $0.trigger == .immediate }.map(\.shortcut))
        let delimited = Set(entries.lazy.filter { $0.trigger == .delimiter }.map(\.shortcut))
        guard !immediates.isEmpty else { return result }
        for b in seen {
            let chars = Array(b)
            // An immediate shortcut ending before b's last character fires before b is complete. If b waits for a
            // delimiter, an immediate suffix of b also fires first (immediate wins on the same keystroke).
            let lastEnd = delimited.contains(b) ? chars.count : chars.count - 1
            for start in 0..<chars.count {
                for end in (start + 1)..<(lastEnd + 1) where !(start == 0 && end == chars.count) {
                    let a = String(chars[start..<end])
                    guard immediates.contains(a), focus.map({ $0.contains(a) || $0.contains(b) }) ?? true else { continue }
                    result.append(Conflict(shortcut: a, other: b, reason: "\(a) expands while typing \(b), so \(b) can never be typed"))
                }
            }
        }
        return result
    }
}

extension SnippetRules {
    /// Shortcut multiplicities of a library, built once per load so conflicts for one edited shortcut need no
    /// per-keystroke copy of every other shortcut. Counts (not sets): the edited snippet's stored entry is excluded.
    public struct ShortcutTable: Sendable {
        /// Every shortcut, with how many entries use it.
        public let counts: [String: Int]
        /// How many of those entries are immediate (the rest wait for a delimiter).
        public let immediate: [String: Int]

        public init(_ entries: some Sequence<(shortcut: String, trigger: Trigger)>) {
            var counts: [String: Int] = [:], immediate: [String: Int] = [:]
            for e in entries {
                counts[e.shortcut, default: 0] += 1
                if e.trigger == .immediate { immediate[e.shortcut, default: 0] += 1 }
            }
            self.counts = counts
            self.immediate = immediate
        }

        public init(_ snippets: [Snippet]) { self.init(snippets.lazy.map { (shortcut: $0.shortcut, trigger: $0.trigger) }) }
    }

    /// The conflicts `conflicts(in: others + [(shortcut, trigger)], focus: [shortcut])` reports (same set; duplicates
    /// first), where `others` is `table` minus `excluding` (the edited snippet's stored entry, if any). Scans `shortcut`'s
    /// own substrings, and the other shortcuts only for occurrences of `shortcut` itself when it is immediate.
    public static func conflicts(for shortcut: String, trigger: Trigger, in table: ShortcutTable,
                                 excluding: (shortcut: String, trigger: Trigger)? = nil) -> [Conflict] {
        func count(_ x: String) -> Int {
            (table.counts[x] ?? 0) - (excluding?.shortcut == x ? 1 : 0) + (x == shortcut ? 1 : 0)
        }
        func immediateCount(_ x: String) -> Int {
            (table.immediate[x] ?? 0) - (excluding.map { $0.shortcut == x && $0.trigger == .immediate } == true ? 1 : 0)
                + (x == shortcut && trigger == .immediate ? 1 : 0)
        }
        func isImmediate(_ x: String) -> Bool { immediateCount(x) > 0 }
        func isDelimited(_ x: String) -> Bool { count(x) - immediateCount(x) > 0 }

        var result: [Conflict] = []
        for _ in 1..<max(count(shortcut), 1) {
            result.append(Conflict(shortcut: shortcut, other: shortcut, reason: "duplicate shortcut"))
        }
        func fires(_ a: String, whileTyping b: String) {
            result.append(Conflict(shortcut: a, other: b, reason: "\(a) expands while typing \(b), so \(b) can never be typed"))
        }
        // Immediate shortcuts inside the focused one (same loop as conflicts(in:focus:) for b == shortcut).
        let own = Array(shortcut)
        let ownLastEnd = isDelimited(shortcut) ? own.count : own.count - 1
        for start in 0..<own.count {
            for end in (start + 1)..<max(ownLastEnd + 1, start + 1) where !(start == 0 && end == own.count) {
                let a = String(own[start..<end])
                if isImmediate(a) { fires(a, whileTyping: shortcut) }
            }
        }
        // The focused shortcut inside every other one, compared character by character (no substring allocation).
        guard isImmediate(shortcut), !own.isEmpty else { return result }
        for b in table.counts.keys where b != shortcut && count(b) > 0 {
            let chars = Array(b)
            let lastEnd = isDelimited(b) ? chars.count : chars.count - 1
            guard lastEnd >= own.count else { continue }
            for start in 0...(lastEnd - own.count) where !(start == 0 && own.count == chars.count)
                && chars[start..<(start + own.count)].elementsEqual(own) {
                fires(shortcut, whileTyping: b)
            }
        }
        return result
    }
}

/// JSON interchange format for `keyloom import/export`. v2 adds opt-in variables and counters and export metadata;
/// v1 archives (snippets and folders only) still decode.
public struct SnippetArchive: Codable, Sendable {
    public static let formatName = "keyloom"
    public static let currentVersion = 2
    public static let maxSnippets = 100_000
    public static let maxVariables = 10_000
    /// Largest archive file accepted for import (checked before reading it).
    public static let maxBytes: Int64 = 50_000_000

    public struct Metadata: Codable, Equatable, Sendable {
        public var exportedAt: Date?
        public var generator: String?
        /// True when only part of the library was exported.
        public var selective: Bool?

        public init(exportedAt: Date? = Date(), generator: String? = "Keyloom", selective: Bool? = nil) {
            self.exportedAt = exportedAt; self.generator = generator; self.selective = selective
        }
    }

    public var format: String
    public var version: Int
    public var snippets: [Snippet]
    /// All folder names, so empty folders survive a round trip. Optional: older archives don't have it.
    public var folders: [String]?
    /// Template variables (v2, opt-in at export and import).
    public var variables: [String: String]?
    /// Counter values (v2, opt-in at export and import).
    public var counters: [String: Int]?
    public var metadata: Metadata?

    public init(snippets: [Snippet], folders: [String]? = nil, variables: [String: String]? = nil, counters: [String: Int]? = nil,
                metadata: Metadata? = nil) {
        format = Self.formatName; version = Self.currentVersion; self.snippets = snippets; self.folders = folders
        self.variables = variables; self.counters = counters; self.metadata = metadata
    }

    public static func decode(_ data: Data) throws -> SnippetArchive {
        let d = JSONDecoder(); d.dateDecodingStrategy = .iso8601
        let archive: SnippetArchive
        do { archive = try d.decode(SnippetArchive.self, from: data) } catch {
            throw ValidationError("not a valid Keyloom JSON archive: \(error.localizedDescription)")
        }
        guard archive.format == formatName else { throw ValidationError("unknown format \"\(archive.format)\"") }
        guard archive.version >= 1 else { throw ValidationError("invalid archive version \(archive.version)") }
        guard archive.version <= currentVersion else { throw ValidationError("archive version \(archive.version) is newer than supported (\(currentVersion))") }
        guard archive.snippets.count <= maxSnippets else { throw ValidationError("archive has more than \(maxSnippets) snippets") }
        guard (archive.variables?.count ?? 0) <= maxVariables, (archive.counters?.count ?? 0) <= maxVariables else {
            throw ValidationError("archive has more than \(maxVariables) variables or counters")
        }
        return archive
    }

    public func encode() throws -> Data {
        let e = JSONEncoder(); e.dateEncodingStrategy = .iso8601; e.outputFormatting = [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]
        return try e.encode(self)
    }
}
