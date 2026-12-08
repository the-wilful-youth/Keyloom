import AppKit
import KeyloomAppModel
import UniformTypeIdentifiers

/// Native panels and alerts around ArchiveService / LocalData / UpdateChecker (KeyloomAppModel), which hold the logic.
@MainActor
enum ArchiveTransfer {
    static func runImport(format: ImportFormat?) {
        let panel = NSOpenPanel()
        panel.allowsMultipleSelection = false
        panel.message = "Choose a file to import: a Keyloom export, CSV/TSV, Espanso YAML or macOS text replacements"
        guard panel.runModal() == .OK, let url = panel.url else { return }
        do {
            let plan = try ArchiveService.prepareImport(from: url, format: format) // validates everything, writes nothing
            let confirm = NSAlert()
            confirm.messageText = "Import \(plan.snippets.count) snippet(s)?"
            var lines = ["Format: \(plan.format.rawValue). They are added to your library, with their folders. Existing snippets are not changed."]
            if plan.rejectedCount > 0 { lines.append("\(plan.rejectedCount) record(s) can't be imported and will be skipped.") }
            if !plan.notes.isEmpty { lines.append("Check before importing:\n• " + plan.notes.joined(separator: "\n• ")) }
            if !plan.warnings.isEmpty {
                lines.append("Warnings:\n• " + plan.warnings.prefix(10).joined(separator: "\n• ")
                             + (plan.warnings.count > 10 ? "\n(+\(plan.warnings.count - 10) more)" : ""))
            }
            confirm.informativeText = lines.joined(separator: "\n\n")
            let variables = NSButton(checkboxWithTitle: "Also import \(plan.variableCount) variable(s) (replaces same-named ones)", target: nil, action: nil)
            let counters = NSButton(checkboxWithTitle: "Also import \(plan.counterCount) counter(s) (never moves one back)", target: nil, action: nil)
            let extras = [plan.variableCount > 0 ? variables : nil, plan.counterCount > 0 ? counters : nil].compactMap { $0 }
            if !extras.isEmpty {
                let stack = NSStackView(views: extras)
                stack.orientation = .vertical
                stack.alignment = .leading
                stack.frame = NSRect(x: 0, y: 0, width: 360, height: CGFloat(extras.count) * 22)
                confirm.accessoryView = stack
            }
            confirm.addButton(withTitle: "Import")
            confirm.addButton(withTitle: "Cancel")
            guard confirm.runModal() == .alertFirstButtonReturn else { return }
            try ArchiveService.commitImport(plan, includeVariables: variables.state == .on, includeCounters: counters.state == .on)
            inform("Imported \(plan.snippets.count) snippet(s).")
        } catch {
            inform("Nothing was imported.", detail: UserMessage.withDetails(error), style: .warning)
        }
    }

    static func runExport(scope: ArchiveService.ExportScope, format: ArchiveService.ExportFormat, variables: Set<String>, counters: Bool) {
        let panel = NSSavePanel()
        panel.allowedContentTypes = [format == .csv ? .commaSeparatedText : .json]
        panel.nameFieldStringValue = "Keyloom snippets.\(format.rawValue)"
        panel.message = "Exports are clear text. The file is readable only by you."
        guard panel.runModal() == .OK, let url = panel.url else { return }
        do {
            let n = try ArchiveService.export(to: url, scope: scope, format: format, variableNames: format == .csv ? [] : variables,
                                              includeCounters: format == .json && counters)
            inform("Exported \(n) snippet(s).")
        } catch {
            inform("Export failed.", detail: UserMessage.withDetails(error), style: .warning)
        }
    }

    static func runBackup(includeSensitive: Bool) {
        let panel = NSSavePanel()
        panel.nameFieldStringValue = "Keyloom backup \(Date().formatted(.iso8601.year().month().day())).sqlite3"
        panel.message = includeSensitive ? "The backup includes sensitive variables." : "Sensitive variables are left out of the backup."
        guard panel.runModal() == .OK, let url = panel.url else { return }
        guard url.resolvingSymlinksInPath().deletingLastPathComponent().path != LocalData.supportDirectory.resolvingSymlinksInPath().path else {
            inform("Choose another folder.", detail: "A backup can't be saved inside Keyloom's own data folder.", style: .warning)
            return
        }
        // NSSavePanel already confirmed replacing; the store refuses to overwrite, so remove the old file first.
        try? FileManager.default.removeItem(at: url)
        do {
            try ArchiveService.backup(to: url, includeSensitiveVariables: includeSensitive)
            inform("Backup saved.", detail: url.path)
        } catch {
            inform("Backup failed.", detail: UserMessage.withDetails(error), style: .warning)
        }
    }

    static func runRestore(model: AppModel) {
        let agent = model.agent
        let panel = NSOpenPanel()
        panel.allowsMultipleSelection = false
        panel.message = "Choose a Keyloom backup"
        guard panel.runModal() == .OK, let url = panel.url else { return }
        do {
            let info = try ArchiveService.inspectBackup(at: url)
            let confirm = NSAlert()
            confirm.messageText = "Replace your library with this backup?"
            confirm.informativeText = """
                The backup holds \(info.snippets) snippet(s) in \(info.folders) folder(s). Everything in your current library is replaced; \
                the current database is kept next to it (…before-restore-…) in case you need it back.
                \(agent.isRunning && !agent.isPaused ? "\nTip: pause expansion first, then resume after restoring." : "")
                """
            confirm.alertStyle = .warning
            confirm.addButton(withTitle: "Restore")
            confirm.addButton(withTitle: "Cancel")
            guard confirm.runModal() == .alertFirstButtonReturn else { return }
            // Validated restore off the main thread; refuses while another data operation runs.
            Task { @MainActor in
                do {
                    let kept = try await model.restoreBackup(from: url)
                    inform("Backup restored.", detail: "The previous database was kept as \(kept.lastPathComponent).")
                } catch {
                    inform("Nothing was restored.", detail: UserMessage.withDetails(error), style: .warning)
                }
            }
        } catch {
            inform("Nothing was restored.", detail: UserMessage.withDetails(error), style: .warning)
        }
    }

    /// Confirmed twice; recommends exporting first. Stops the agent, then removes the support folder.
    static func runDeleteAll(model: AppModel) {
        let first = NSAlert()
        first.messageText = "Delete all Keyloom data on this Mac?"
        first.informativeText = "This removes every snippet, folder, variable, counter and the backups Keyloom kept when restoring, from \(LocalData.supportDirectory.path). It can't be undone. Export your snippets first if you might want them back."
        first.alertStyle = .critical
        first.addButton(withTitle: "Continue…")
        first.addButton(withTitle: "Cancel")
        first.addButton(withTitle: "Export First…")
        switch first.runModal() {
        case .alertFirstButtonReturn: break
        case .alertThirdButtonReturn: runExport(scope: .all, format: .json, variables: [], counters: false); return
        default: return
        }
        let second = NSAlert()
        second.messageText = "Delete everything now?"
        second.informativeText = "The expansion agent is stopped first. Shortcuts stop working until you add snippets again."
        second.alertStyle = .critical
        let key = NSButton(checkboxWithTitle: "Also remove the sync key from this Mac's keychain", target: nil, action: nil)
        key.state = .on
        key.toolTip = "Without it, this Mac can't read the sync folder again until you join with the recovery code."
        let login = NSButton(checkboxWithTitle: "Also remove Keyloom's login items (agent and app)", target: nil, action: nil)
        login.state = .on
        login.toolTip = "Nothing of Keyloom starts at login any more. You can turn it back on in Settings."
        let stack = NSStackView(views: [key, login])
        stack.orientation = .vertical
        stack.alignment = .leading
        stack.frame = NSRect(x: 0, y: 0, width: 380, height: 46)
        second.accessoryView = stack
        second.addButton(withTitle: "Delete All Data")
        second.addButton(withTitle: "Cancel")
        second.buttons.first?.hasDestructiveAction = true
        guard second.runModal() == .alertFirstButtonReturn else { return }
        let removeKey = key.state == .on, removeLogin = login.state == .on
        // Off the main thread: stops the agent (bounded) first and deletes nothing if it can't be confirmed stopped.
        Task { @MainActor in
            let problems = await model.deleteAllLocalData(removeSyncKey: removeKey, removeLoginItems: removeLogin)
            if problems.isEmpty { inform("All local data was deleted.") }
            else { inform("Some data couldn't be deleted.", detail: problems.joined(separator: "\n"), style: .warning) }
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

/// "Check for Updates…": alerts around UpdateChecker. Never installs; reveals the verified download.
@MainActor
enum UpdateFlow {
    static func run(_ updates: UpdateChecker) async {
        NSApp.activate()
        await updates.check()
        switch updates.state {
        case .unverifiable:
            offerReleasesPage("Updates can't be verified in this build", detail: "This copy of Keyloom has no update signing key, so it won't download anything. You can check the releases page yourself.")
        case .upToDate(let v):
            ArchiveTransfer.inform("Keyloom \(v) is up to date.")
        case .unsupported(let v, let min):
            ArchiveTransfer.inform("Keyloom \(v) needs macOS \(min) or later.")
        case .available(let v, let notes):
            let alert = NSAlert()
            alert.messageText = "Keyloom \(v) is available"
            alert.informativeText = String(notes.prefix(2000))
            alert.addButton(withTitle: "Download")
            alert.addButton(withTitle: "Later")
            guard alert.runModal() == .alertFirstButtonReturn else { updates.reset(); return }
            await updates.download()
            if case .downloaded(let file) = updates.state {
                NSWorkspace.shared.activateFileViewerSelecting([file])
                ArchiveTransfer.inform("Download verified", detail: "To update: quit Keyloom, move the current Keyloom.app to a backup folder, unzip the new one into its place and open it. macOS may ask you to allow the permissions again.")
            } else if case .failed(let m) = updates.state {
                ArchiveTransfer.inform("Update failed", detail: m, style: .warning)
            }
        case .failed(let m):
            offerReleasesPage("Couldn't check for updates", detail: m)
        default:
            break
        }
        updates.reset()
    }

    private static func offerReleasesPage(_ title: String, detail: String) {
        let alert = NSAlert()
        alert.messageText = title
        alert.informativeText = detail
        alert.addButton(withTitle: "Open Releases Page")
        alert.addButton(withTitle: "OK")
        if alert.runModal() == .alertFirstButtonReturn { NSWorkspace.shared.open(UpdateChecker.releasesPage) }
    }
}
