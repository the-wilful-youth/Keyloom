import Foundation
import KeyloomCore

/// RFC 4180 CSV (and the same rules with a tab for TSV): quoted fields may contain the delimiter, `""` and line breaks.
/// Strict: a quote inside an unquoted field or text after a closing quote is an error, so nothing is guessed.
public enum DelimitedText {
    public static let columns = ["shortcut", "content", "name", "folder", "description", "trigger", "template", "enabled"]

    struct Row { var line: Int; var fields: [String]; var raw: String }

    static func parse(_ text: String, delimiter: Character) throws -> [Row] {
        var rows: [Row] = []
        var fields: [String] = [], field = "", raw = ""
        var length = 0  // characters in `field` (String.count is O(n))
        var inQuotes = false, afterQuote = false
        var line = 1, recordLine = 1
        func isBreak(_ c: Character) -> Bool { c == "\n" || c == "\r" || c == "\r\n" }
        func endField() throws {
            guard fields.count < ImportLimits.maxColumns else { throw ImportError("more than \(ImportLimits.maxColumns) columns", line: recordLine) }
            fields.append(field); field = ""; length = 0; afterQuote = false
        }
        func endRow() throws {
            try endField()
            rows.append(Row(line: recordLine, fields: fields, raw: raw))
            guard rows.count <= ImportLimits.maxRecords + 1 else { throw ImportError("more than \(ImportLimits.maxRecords) records") }
            fields = []; raw = ""; recordLine = line
        }
        for c in text {
            if isBreak(c) { line += 1 }
            if inQuotes {
                if c == "\"" { inQuotes = false; afterQuote = true } else { field.append(c == "\r\n" ? "\n" : c) }
                raw.append(c)
                length += 1
                guard length <= ImportLimits.maxFieldLength else { throw ImportError("field is longer than \(ImportLimits.maxFieldLength) characters", line: recordLine) }
                continue
            }
            if afterQuote, c == "\"" { field.append("\""); inQuotes = true; afterQuote = false; raw.append(c); continue }
            if c == delimiter { try endField(); raw.append(c); continue }
            if isBreak(c) { try endRow(); continue }
            if afterQuote { throw ImportError("unexpected text after a closing quote", line: line) }
            if c == "\"" {
                guard field.isEmpty else { throw ImportError("quote inside an unquoted field (quote the whole field and double inner quotes)", line: line) }
                inQuotes = true
            } else {
                field.append(c)
                length += 1
                guard length <= ImportLimits.maxFieldLength else { throw ImportError("field is longer than \(ImportLimits.maxFieldLength) characters", line: recordLine) }
            }
            raw.append(c)
        }
        if inQuotes { throw ImportError("unterminated quoted field", line: recordLine) }
        if !field.isEmpty || !fields.isEmpty || afterQuote { try endRow() }
        return rows
    }

    static func candidates(_ text: String, delimiter: Character, warnings: inout [ImportWarning]) throws -> [Candidate] {
        let rows = try parse(text, delimiter: delimiter)
        guard let header = rows.first else { throw ImportError("file is empty") }
        let names = header.fields.map { $0.trimmingCharacters(in: .whitespaces).lowercased() }
        var col: [String: Int] = [:]
        for (i, n) in names.enumerated() where !n.isEmpty {
            guard col[n] == nil else { throw ImportError("duplicate column “\(n)” in the header", line: 1) }
            col[n] = i
        }
        guard col["shortcut"] != nil, col["content"] != nil else {
            throw ImportError("the header row must name the columns, including shortcut and content (found: \(names.joined(separator: ", ")))", line: 1)
        }
        let ignored = names.filter { !$0.isEmpty && !columns.contains($0) }
        if !ignored.isEmpty { warnings.append(ImportWarning(line: 1, message: "ignored column(s): \(ignored.joined(separator: ", "))")) }

        var out: [Candidate] = []
        for (n, row) in rows.dropFirst().enumerated() {
            if row.fields == [""] { continue }  // blank line
            func reject(_ m: String) { warnings.append(ImportWarning(record: n + 1, line: row.line, message: m, source: row.raw, rejected: true)) }
            guard row.fields.count == names.count else { reject("has \(row.fields.count) fields, the header has \(names.count)"); continue }
            func value(_ k: String) -> String? { col[k].map { row.fields[$0] }.flatMap { $0.isEmpty ? nil : $0 } }
            func flag(_ k: String, default d: Bool) -> Bool? {
                guard let v = value(k)?.lowercased() else { return d }
                return ["true", "yes", "1"].contains(v) ? true : ["false", "no", "0"].contains(v) ? false : nil
            }
            let shortcut = row.fields[col["shortcut"]!]
            var trig = Trigger.immediate
            if let t = value("trigger") {
                guard let v = Trigger(rawValue: t.lowercased()) else { reject("trigger “\(t)” must be immediate or delimiter"); continue }
                trig = v
            }
            guard let isTemplate = flag("template", default: false) else { reject("template must be true/false, yes/no or 1/0"); continue }
            guard let enabled = flag("enabled", default: true) else { reject("enabled must be true/false, yes/no or 1/0"); continue }
            let s = Snippet(name: value("name") ?? shortcut, shortcut: shortcut, content: row.fields[col["content"]!],
                            description: value("description"), folder: value("folder"), isTemplate: isTemplate, trigger: trig, enabled: enabled)
            out.append(Candidate(snippet: s, record: n + 1, line: row.line, source: row.raw))
        }
        return out
    }

    /// Exports with the columns `columns`, CRLF line ends (RFC 4180), quoting only where needed.
    /// Note: spreadsheet apps may treat cells starting with =, +, - or @ as formulas; values are written unchanged.
    public static func encode(_ snippets: [Snippet], delimiter: Character = ",") -> String {
        func cell(_ s: String) -> String {
            guard s.contains(where: { $0 == delimiter || $0 == "\"" || $0.isNewline }) else { return s }
            return "\"" + s.replacingOccurrences(of: "\"", with: "\"\"") + "\""
        }
        var out = columns.joined(separator: String(delimiter)) + "\r\n"
        for s in snippets {
            let fields = [s.shortcut, s.content, s.name, s.folder ?? "", s.description ?? "", s.trigger.rawValue,
                          s.isTemplate ? "true" : "false", s.enabled ? "true" : "false"]
            out += fields.map(cell).joined(separator: String(delimiter)) + "\r\n"
        }
        return out
    }
}
