import AppKit
import KeyloomCore
import KeyloomStorage
import UniformTypeIdentifiers

/// JSON import/export through native panels. Uses the same archive format, limits and all-or-nothing import as
/// `keyloom import/export`: a dry run validates everything before the user confirms, and nothing changes on failure.
@MainActor
enum ArchiveTransfer {
    static func runImport() {
        let panel = NSOpenPanel()
        panel.allowedContentTypes = [.json]
        panel.allowsMultipleSelection = false
        panel.message = "Choose a Keyloom JSON export"
        guard panel.runModal() == .OK, let url = panel.url else { return }
        do {
            let size = (try FileManager.default.attributesOfItem(atPath: url.path)[.size] as? Int64) ?? 0
            guard size <= SnippetArchive.maxBytes else { throw ValidationError("the file is larger than 50 MB") }
            let archive = try SnippetArchive.decode(Data(contentsOf: url))
            let store = try SnippetStore()
            defer { store.close() }
            try store.importSnippets(archive.snippets, dryRun: true) // validates and conflict-checks everything
            let confirm = NSAlert()
            confirm.messageText = "Import \(archive.snippets.count) snippet(s)?"
            confirm.informativeText = "They are added to your library. Existing snippets are not changed."
            confirm.addButton(withTitle: "Import")
            confirm.addButton(withTitle: "Cancel")
            guard confirm.runModal() == .alertFirstButtonReturn else { return }
            try store.importSnippets(archive.snippets)
            ChangeNotification.post()
            inform("Imported \(archive.snippets.count) snippet(s).")
        } catch {
            inform("Nothing was imported.", detail: String(describing: error), style: .warning)
        }
    }

    static func runExport() {
        let panel = NSSavePanel()
        panel.allowedContentTypes = [.json]
        panel.nameFieldStringValue = "Keyloom snippets.json"
        panel.message = "Exports contain every snippet in clear text. The file is readable only by you."
        guard panel.runModal() == .OK, let url = panel.url else { return }
        do {
            let store = try SnippetStore()
            defer { store.close() }
            let snippets = try store.all()
            let data = try SnippetArchive(snippets: snippets).encode()
            guard FileManager.default.createFile(atPath: url.path, contents: data, attributes: [.posixPermissions: 0o600]) else {
                throw CocoaError(.fileWriteUnknown)
            }
            inform("Exported \(snippets.count) snippet(s).")
        } catch {
            inform("Export failed.", detail: String(describing: error), style: .warning)
        }
    }

    static func inform(_ message: String, detail: String = "", style: NSAlert.Style = .informational) {
        let alert = NSAlert()
        alert.messageText = message
        alert.informativeText = detail
        alert.alertStyle = style
        alert.runModal()
    }
}
