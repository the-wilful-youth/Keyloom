// KeyloomMigration: turns other tools' export files into an ImportPlan. Pure parsing: nothing in an imported file is
// executed, fetched or evaluated, and nothing is written; the store does the final all-or-nothing import.
import Foundation
import KeyloomCore
import KeyloomTemplates

public enum ImportFormat: String, CaseIterable, Sendable {
    case keyloom, csv, tsv, espanso, macos, textblaze

    /// Detection from the file extension, then the content. Throws if neither is conclusive (pass a format explicitly).
    public static func detect(_ data: Data, fileExtension: String?) throws -> ImportFormat {
        let head = data.prefix(512)
        if head.starts(with: Array("bplist00".utf8)) { return .macos }
        let text = String(decoding: head, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines.union(["\u{FEFF}"]))
        switch fileExtension?.lowercased() {
        case "json": return .keyloom
        case "csv": return .csv
        case "tsv", "tab": return .tsv
        case "yml", "yaml": return .espanso
        case "plist": return .macos
        default: break
        }
        if text.hasPrefix("<?xml") || text.hasPrefix("<!DOCTYPE plist") || text.hasPrefix("<plist") { return .macos }
        if text.hasPrefix("{") { return .keyloom }
        if text.hasPrefix("matches:") || text.hasPrefix("global_vars:") { return .espanso }
        throw ImportError("can't tell the file's format; pass --format keyloom|csv|tsv|espanso|macos|textblaze")
    }
}

public struct ImportWarning: Equatable, Sendable, CustomStringConvertible {
    /// 1-based record number in the source (match, row, entry), nil for file-level warnings.
    public var record: Int?
    /// 1-based line in the source, when the format has lines.
    public var line: Int?
    public var message: String
    /// The record's original text, so nothing is lost even when it can't be mapped.
    public var source: String?
    /// The record is not in the plan.
    public var rejected: Bool

    public init(record: Int? = nil, line: Int? = nil, message: String, source: String? = nil, rejected: Bool = false) {
        self.record = record; self.line = line; self.message = message; self.source = source; self.rejected = rejected
    }

    public var description: String {
        let place = [line.map { "line \($0)" }, record.map { "record \($0)" }].compactMap { $0 }.joined(separator: ", ")
        return (place.isEmpty ? "" : "\(place): ") + (rejected ? "skipped: " : "") + message
    }
}

public struct ImportPlan: Sendable {
    public var snippets: [Snippet]
    public var folders: [String]
    public var warnings: [ImportWarning]
    /// Keyloom archives only: carried so the caller can opt in to importing them (`SnippetStore.importArchive`).
    public var variables: [String: String] = [:]
    public var counters: [String: Int] = [:]
    public var rejectedCount: Int { warnings.filter(\.rejected).count }
}

/// Malformed or oversized input: nothing is imported.
public struct ImportError: Error, Equatable, CustomStringConvertible {
    public let description: String
    public init(_ message: String, line: Int? = nil) { description = line.map { "line \($0): \(message)" } ?? message }
}

public enum ImportLimits {
    public static let maxBytes = SnippetArchive.maxBytes
    public static let maxRecords = SnippetArchive.maxSnippets
    public static let maxFieldLength = 200_000
    public static let maxColumns = 256
    public static let maxNesting = YAMLSubset.maxDepth
    public static let maxLineLength = YAMLSubset.maxLineLength
}

/// One snippet an adapter produced, before validation.
struct Candidate {
    var snippet: Snippet
    var record: Int
    var line: Int?
    var source: String?
}

public enum Importer {
    public static func plan(_ data: Data, format: ImportFormat) throws -> ImportPlan {
        guard data.count <= ImportLimits.maxBytes else { throw ImportError("file is larger than 50 MB") }
        var warnings: [ImportWarning] = []
        var folders: [String] = []
        var archive: SnippetArchive?
        let candidates: [Candidate]
        switch format {
        case .keyloom:
            let decoded: SnippetArchive
            do { decoded = try SnippetArchive.decode(data) } catch let e as ValidationError { throw ImportError(e.description) }
            archive = decoded
            folders = decoded.folders ?? []
            candidates = decoded.snippets.enumerated().map { Candidate(snippet: $1, record: $0 + 1) }
        case .csv, .tsv:
            candidates = try DelimitedText.candidates(try text(data), delimiter: format == .csv ? "," : "\t", warnings: &warnings)
        case .espanso:
            candidates = try Espanso.candidates(try text(data), warnings: &warnings)
        case .macos:
            candidates = try macOSReplacements(data, warnings: &warnings)
        case .textblaze:
            // TODO(textblaze): Text Blaze exports JSON from its dashboard, but the schema isn't publicly documented
            // (docs/user-guide/migration.md). Implement only against a real sample export, with fixtures.
            throw ImportError("""
                Text Blaze import isn't supported yet: its export format isn't publicly documented, and Keyloom doesn't guess. \
                Please share a sample export (with private text removed) so an adapter can be built and tested against it. \
                Meanwhile, copy snippets into a CSV file (columns shortcut,content,name,folder) and use --format csv.
                """)
        }
        var plan = try finalize(candidates, folders: folders, warnings: warnings)
        plan.variables = archive?.variables ?? [:]
        plan.counters = archive?.counters ?? [:]
        return plan
    }

    /// UTF-8 (BOM optional) or UTF-16 with a BOM (Excel's "Unicode text"); the BOM is dropped.
    static func text(_ data: Data) throws -> String {
        if data.starts(with: [0xFF, 0xFE]) || data.starts(with: [0xFE, 0xFF]) {
            guard let s = String(data: data, encoding: .utf16) else { throw ImportError("file is not valid UTF-16") }
            return s.hasPrefix("\u{FEFF}") ? String(s.dropFirst()) : s
        }
        guard let s = String(data: data, encoding: .utf8) else { throw ImportError("file is not valid UTF-8") }
        return s.hasPrefix("\u{FEFF}") ? String(s.dropFirst()) : s
    }

    /// Policy (docs/user-guide/migration.md): records failing SnippetRules or template compilation are skipped with a warning;
    /// an unusable folder name is dropped (snippet unfiled) with a warning; shortcut conflicts are warnings here and
    /// are enforced by the store's all-or-nothing import.
    static func finalize(_ candidates: [Candidate], folders extra: [String], warnings start: [ImportWarning]) throws -> ImportPlan {
        guard candidates.count <= ImportLimits.maxRecords else { throw ImportError("more than \(ImportLimits.maxRecords) snippets") }
        var warnings = start
        var accepted: [Snippet] = []
        for c in candidates {
            var s = c.snippet
            func warn(_ m: String, rejected: Bool) {
                warnings.append(ImportWarning(record: c.record, line: c.line, message: "\(s.shortcut): \(m)", source: c.source, rejected: rejected))
            }
            if let f = s.folder {
                if let p = SnippetRules.folderNameProblem(f) { warn("folder ignored (\(p))", rejected: false); s.folder = nil }
                else { s.folder = f.trimmingCharacters(in: .whitespacesAndNewlines) }
            }
            do { try SnippetRules.validate(s) } catch let e as ValidationError { warn(e.description, rejected: true); continue }
            if s.isTemplate {
                do { _ = try TemplateCompiler.compile(s.content) } catch let e as TemplateError {
                    warn("template \(e.located(in: s.content))", rejected: true); continue
                }
            }
            accepted.append(s)
        }
        let conflicts = SnippetRules.conflicts(in: accepted.map { ($0.shortcut, $0.trigger) })
        for c in conflicts.prefix(50) { warnings.append(ImportWarning(message: "conflict: \(c.description)")) }
        if conflicts.count > 50 { warnings.append(ImportWarning(message: "conflict: \(conflicts.count - 50) more")) }

        var names: [String] = [], seen: Set<String> = []
        for f in extra + accepted.compactMap(\.folder) {
            let t = f.trimmingCharacters(in: .whitespacesAndNewlines)
            if SnippetRules.folderNameProblem(t) == nil, seen.insert(t.lowercased()).inserted { names.append(t) }
        }
        return ImportPlan(snippets: accepted, folders: names, warnings: warnings)
    }

    // MARK: macOS Text Replacements

    /// The file System Settings → Keyboard → Text Replacements writes when entries are dragged out ("Text Substitutions.plist"
    /// or "property list.plist"): a property-list array of dictionaries with `shortcut` and `phrase` strings.
    /// Verified against a real export (macOS 27.3, XML plist, array of {phrase, shortcut}); docs/user-guide/migration.md.
    /// Binary plists (`bplist00`) take the same path, since Finder may produce either; binary is untested with a real export.
    /// Phrases are kept byte-for-byte (CRLF included), never compiled as templates.
    static func macOSReplacements(_ data: Data, warnings: inout [ImportWarning]) throws -> [Candidate] {
        let root: Any
        do { root = try PropertyListSerialization.propertyList(from: data, format: nil) } catch {
            throw ImportError("not a property list: \(error.localizedDescription)")
        }
        guard let items = root as? [Any] else { throw ImportError("expected a list of text replacements (an array of dictionaries)") }
        guard items.count <= ImportLimits.maxRecords else { throw ImportError("more than \(ImportLimits.maxRecords) entries") }
        var out: [Candidate] = []
        for (n, item) in items.enumerated() {
            guard let d = item as? [String: Any], let shortcut = d["shortcut"] as? String, let phrase = d["phrase"] as? String else {
                warnings.append(ImportWarning(record: n + 1, message: "entry has no shortcut/phrase strings", source: "\(item)", rejected: true))
                continue
            }
            // macOS replaces after a word boundary, which is Keyloom's delimiter trigger.
            out.append(Candidate(snippet: Snippet(name: shortcut, shortcut: shortcut, content: phrase, trigger: .delimiter),
                                 record: n + 1, source: "shortcut: \(shortcut)\nphrase: \(phrase)"))
        }
        return out
    }
}
