import AppKit
import KeyloomAppModel
import UniformTypeIdentifiers

/// Native panels and alerts around ArchiveService (KeyloomAppModel), which holds the import/export logic: the same
/// archive format, limits and all-or-nothing import as `keyloom import/export`.
@MainActor
enum ArchiveTransfer {
    static func runImport() {
        let panel = NSOpenPanel()
        panel.allowedContentTypes = [.json]
        panel.allowsMultipleSelection = false
        panel.message = "Choose a Keyloom JSON export"
        guard panel.runModal() == .OK, let url = panel.url else { return }
        do {
            let plan = try ArchiveService.prepareImport(from: url) // validates everything, writes nothing
            let confirm = NSAlert()
            confirm.messageText = "Import \(plan.snippets.count) snippet(s)?"
            confirm.informativeText = "They are added to your library, with their folders. Existing snippets are not changed."
            confirm.addButton(withTitle: "Import")
            confirm.addButton(withTitle: "Cancel")
            guard confirm.runModal() == .alertFirstButtonReturn else { return }
            try ArchiveService.commitImport(plan)
            inform("Imported \(plan.snippets.count) snippet(s).")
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
            inform("Exported \(try ArchiveService.export(to: url)) snippet(s).")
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
