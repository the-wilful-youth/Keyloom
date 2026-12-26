// Text Blaze JSON export adapter (verified against a real version 7 export).
// Schema: { "version": 7, "folders": [{ "name": "...", "info": "...", "app": "TEXT", "snippets": [{ "name", "shortcut", "type", "text", "html" }] }] }
// Pure parsing: HTML is never rendered or executed; only plain `text` is imported.
import Foundation
import KeyloomCore

enum TextBlaze {
    private struct Export: Decodable {
        let version: Int?
        let folders: [Folder]
    }

    private struct Folder: Decodable {
        let name: String
        let info: String?
        let app: String?
        let snippets: [Entry]
    }

    private struct Entry: Decodable {
        let name: String?
        let shortcut: String?
        let type: String?
        let text: String?
        let html: String?
    }

    /// True when `data` parses as a JSON object with a `folders` array and without Keyloom's `"format": "keyloom"`.
    static func looksLikeExport(_ data: Data) -> Bool {
        guard let object = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any],
              object["format"] == nil,
              object["folders"] is [[String: Any]] else { return false }
        return true
    }

    static func candidates(_ data: Data, folders: inout [String], warnings: inout [ImportWarning]) throws -> [Candidate] {
        let decoded: Export
        do {
            decoded = try JSONDecoder().decode(Export.self, from: data)
        } catch {
            throw ImportError("not a Text Blaze export: expected a JSON object with a \"folders\" array")
        }

        var out: [Candidate] = []
        var record = 0
        for folder in decoded.folders {
            let folderName = folder.name.trimmingCharacters(in: .whitespacesAndNewlines)
            if !folderName.isEmpty { folders.append(folderName) }
            for entry in folder.snippets {
                record += 1
                guard record <= ImportLimits.maxRecords else {
                    throw ImportError("more than \(ImportLimits.maxRecords) snippets")
                }
                guard let rawShortcut = entry.shortcut, !rawShortcut.isEmpty,
                      let rawText = entry.text else {
                    warnings.append(ImportWarning(record: record, message: "entry is missing shortcut or text", rejected: true))
                    continue
                }
                guard rawText.count <= ImportLimits.maxFieldLength else {
                    warnings.append(ImportWarning(record: record, message: "\(rawShortcut): text exceeds maximum length", rejected: true))
                    continue
                }
                let rawName = entry.name?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
                let name = rawName.isEmpty ? rawShortcut : rawName
                if entry.type?.lowercased() == "html" {
                    warnings.append(ImportWarning(record: record, message: "\(rawShortcut): HTML formatting stripped; plain text kept"))
                }
                let snippet = Snippet(name: name, shortcut: rawShortcut, content: rawText,
                                      folder: folderName.isEmpty ? nil : folderName, trigger: .immediate)
                out.append(Candidate(snippet: snippet, record: record, source: "\(rawShortcut)\n\(rawText)"))
            }
        }
        return out
    }
}
