import AppKit
import KeyloomAppModel
import KeyloomStorage
import UniformTypeIdentifiers

/// Native panels and alerts around ArchiveService / LocalData / UpdateChecker (KeyloomAppModel), which hold the logic.
@MainActor
enum ArchiveTransfer {
    static func progressTitle(_ operation: AppModel.DataOperation) -> String {
        switch operation {
        case .restoring: return "Restoring Backup…"
        case .deletingAllData: return "Deleting Local Data…"
        case .transferringArchive: return "Working with Archive…"
        }
    }

    static func runImport(format: ImportFormat?) {
        let panel = NSOpenPanel()
        panel.allowsMultipleSelection = false
        panel.message = "Choose a file to import: a Keyloom export, CSV/TSV, Espanso YAML or macOS text replacements"
        guard panel.runModal() == .OK, let url = panel.url else { return }
        Task { await previewImport(from: url, format: format) }
    }

    private static func previewImport(from url: URL, format: ImportFormat?) async {
        let model = AppModel.shared
        do {
            let plan = try await model.performArchiveOperation {
                try ArchiveService.prepareImport(from: url, format: format)
            }
            let confirm = NSAlert()
            confirm.messageText = "Import \(counted(plan.snippets.count, "snippet"))?"
            var lines = ["Format: \(plan.format.rawValue). They are added to your library, with their folders. Existing snippets aren't changed."]
            if plan.rejectedCount > 0 { lines.append("\(counted(plan.rejectedCount, "record")) can't be imported and will be skipped.") }
            if !plan.notes.isEmpty { lines.append(bulleted("Check before importing:", plan.notes)) }
            if !plan.warnings.isEmpty { lines.append(bulleted("Warnings:", plan.warnings, limit: 10)) }
            confirm.informativeText = lines.joined(separator: "\n\n")
            let variables = checkbox("Also import \(counted(plan.variableCount, "variable"))",
                                     help: "Replaces variables with the same name.")
            let counters = checkbox("Also import \(counted(plan.counterCount, "counter"))",
                                    help: "A counter is never moved back to a lower number.")
            let extras = [plan.variableCount > 0 ? variables : nil, plan.counterCount > 0 ? counters : nil].compactMap { $0 }
            if !extras.isEmpty { confirm.accessoryView = accessoryStack(extras) }
            confirm.addButton(withTitle: "Import")
            confirm.addButton(withTitle: "Cancel")
            guard confirm.runModal() == .alertFirstButtonReturn else { return }
            let includeVariables = variables.state == .on, includeCounters = counters.state == .on
            try await model.performArchiveOperation {
                try ArchiveService.commitImport(plan, includeVariables: includeVariables, includeCounters: includeCounters, notify: false)
            }
            ChangeNotification.post()
            inform("Imported \(counted(plan.snippets.count, "snippet")).")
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
        guard allowsArchiveDestination(url) else { return }
        Task {
            do {
                let n = try await AppModel.shared.performArchiveOperation {
                    try ArchiveService.export(to: url, scope: scope, format: format, variableNames: format == .csv ? [] : variables,
                                              includeCounters: format == .json && counters)
                }
                inform("Exported \(counted(n, "snippet")).", detail: url.path)
            } catch {
                inform("Export failed.", detail: UserMessage.withDetails(error), style: .warning)
            }
        }
    }

    static func runBackup(includeSensitive: Bool) {
        let panel = NSSavePanel()
        panel.nameFieldStringValue = "Keyloom backup \(Date().formatted(.iso8601.year().month().day())).sqlite3"
        panel.message = includeSensitive ? "The backup includes sensitive variables." : "Sensitive variables are left out of the backup."
        guard panel.runModal() == .OK, let url = panel.url else { return }
        guard allowsArchiveDestination(url) else { return }
        Task {
            do {
                // The save panel confirms replacement. Keep the previous backup until the new file is complete.
                try await AppModel.shared.performArchiveOperation {
                    try ArchiveService.backup(to: url, includeSensitiveVariables: includeSensitive, replacingExisting: true)
                }
                inform("Backup saved.", detail: url.path)
            } catch {
                inform("Backup failed.", detail: UserMessage.withDetails(error), style: .warning)
            }
        }
    }

    static func allowsArchiveDestination(_ url: URL) -> Bool {
        let production = TestIsolation.supportDirectory(home: FileManager.default.homeDirectoryForCurrentUser)
        let databaseDirectory = SnippetStore.defaultURL().deletingLastPathComponent()
        guard isInsideDataDirectory(url, directories: [production, LocalData.supportDirectory, databaseDirectory]) else { return true }
        inform("Choose another folder.", detail: "Save exports and backups outside Keyloom's data folder.", style: .warning)
        return false
    }

    nonisolated static func isInsideDataDirectory(_ url: URL, directories: [URL]) -> Bool {
        let destination = url.resolvingSymlinksInPath().standardizedFileURL.path.lowercased()
        let containingDirectory = url.deletingLastPathComponent().resolvingSymlinksInPath().standardizedFileURL.path.lowercased()
        return directories.contains { directory in
            let path = directory.resolvingSymlinksInPath().standardizedFileURL.path.lowercased()
            return destination == path || destination.hasPrefix(path + "/")
                || containingDirectory == path || containingDirectory.hasPrefix(path + "/")
        }
    }

    /// Folder for automatic backups. Outside Keyloom's data folder, which Delete All removes.
    static func chooseAutoBackupFolder(_ settings: AppSettings) {
        let panel = NSOpenPanel()
        panel.canChooseFiles = false
        panel.canChooseDirectories = true
        panel.canCreateDirectories = true
        panel.prompt = "Choose"
        panel.message = "Choose a folder for automatic backups, for example in iCloud Drive or Google Drive"
        if let base = CloudFolders.available().first?.url { panel.directoryURL = base }
        guard panel.runModal() == .OK, let url = panel.url, allowsArchiveDestination(url.appendingPathComponent("x")) else { return }
        settings.autoBackupFolder = url.standardizedFileURL.path
    }

    /// A printable list of enabled shortcuts by folder; the print panel also saves it as PDF.
    static func printShortcutList() {
        let groups: [ShortcutSheet.Group]
        do {
            let store = try SnippetStore(url: SnippetStore.defaultURL(), mode: .readOnly)
            defer { store.close() }
            groups = ShortcutSheet.groups(try store.all())
        } catch {
            inform("Couldn't read your snippets.", detail: UserMessage.withDetails(error), style: .warning)
            return
        }
        let text = NSMutableAttributedString()
        let paragraph = NSMutableParagraphStyle()
        paragraph.tabStops = [NSTextTab(textAlignment: .left, location: 180)]
        paragraph.headIndent = 180 // long names wrap under the name column
        func add(_ s: String, _ font: NSFont, color: NSColor = .black, style: NSParagraphStyle? = nil) {
            var attributes: [NSAttributedString.Key: Any] = [.font: font, .foregroundColor: color]
            if let style { attributes[.paragraphStyle] = style }
            text.append(NSAttributedString(string: s, attributes: attributes))
        }
        add("Keyloom shortcuts\n", .systemFont(ofSize: 20, weight: .bold))
        add("\(Date().formatted(date: .long, time: .omitted))\n", .systemFont(ofSize: 10), color: .darkGray)
        if groups.isEmpty { add("\nNo enabled snippets.\n", .systemFont(ofSize: 11)) }
        for group in groups {
            add("\n\(group.folder)\n", .systemFont(ofSize: 13, weight: .semibold))
            for row in group.rows {
                add(row.shortcut, .monospacedSystemFont(ofSize: 11, weight: .regular), style: paragraph)
                add("\t\(row.name)\n", .systemFont(ofSize: 11), color: .darkGray, style: paragraph)
            }
        }
        let info = NSPrintInfo.shared.copy() as! NSPrintInfo
        info.isVerticallyCentered = false
        info.horizontalPagination = .fit
        let width = info.paperSize.width - info.leftMargin - info.rightMargin
        let view = NSTextView(frame: NSRect(x: 0, y: 0, width: width, height: 1))
        view.textStorage?.setAttributedString(text)
        view.sizeToFit()
        let operation = NSPrintOperation(view: view, printInfo: info)
        operation.jobTitle = "Keyloom shortcuts"
        operation.run()
    }

    static func runRestore(model: AppModel) {
        let panel = NSOpenPanel()
        panel.allowsMultipleSelection = false
        panel.message = "Choose a Keyloom backup"
        guard panel.runModal() == .OK, let url = panel.url else { return }
        Task { await previewRestore(from: url, model: model) }
    }

    private static func previewRestore(from url: URL, model: AppModel) async {
        do {
            let info = try await model.performArchiveOperation { try ArchiveService.inspectBackup(at: url) }
            let confirm = NSAlert()
            confirm.messageText = "Replace your library with this backup?"
            confirm.informativeText = """
                The backup holds \(counted(info.snippets, "snippet")) in \(counted(info.folders, "folder")). Everything in your current library is replaced; \
                the current database is kept next to it (…before-restore-…) in case you need it back.

                Keyloom stops the expansion agent first if it is running. You can start it again after restoring.
                """
            confirm.alertStyle = .warning
            addDestructiveConfirmation(to: confirm, title: "Restore")
            guard confirm.runModal() == .alertFirstButtonReturn else { return }
            let kept = try await model.restoreBackup(from: url)
            inform("Backup restored.", detail: "The previous database was kept as \(kept.lastPathComponent).")
        } catch {
            inform("Nothing was restored.", detail: UserMessage.withDetails(error), style: .warning)
        }
    }

    /// Confirmed twice; recommends exporting first. Stops the agent, then removes the support folder.
    static func runDeleteAll(model: AppModel) {
        let first = NSAlert()
        first.messageText = "Delete all Keyloom data on this Mac?"
        first.informativeText = """
            This removes every snippet, folder, variable and counter, and the backups Keyloom kept when restoring, from:
            \(LocalData.supportDirectory.path)

            It can't be undone. Export your snippets first if you might want them back.
            """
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
        let key = checkbox("Also remove sync from this Mac's keychain",
                           help: "To sync again, set it up with your sync password.")
        key.state = .on
        let login = checkbox("Also remove Keyloom's login items (agent and app)",
                             help: "Nothing of Keyloom starts at login any more. You can turn it back on in Settings.")
        login.state = .on
        second.accessoryView = accessoryStack([key, login])
        addDestructiveConfirmation(to: second, title: "Delete All Data")
        guard second.runModal() == .alertFirstButtonReturn else { return }
        let removeKey = key.state == .on, removeLogin = login.state == .on
        // Off the main thread: stops the agent (bounded) first and deletes nothing if it can't be confirmed stopped.
        Task { @MainActor in
            let problems = await model.deleteAllLocalData(removeSyncKey: removeKey, removeLoginItems: removeLogin)
            if problems.isEmpty { inform("All local data was deleted.") }
            else { inform("Some data couldn't be deleted.", detail: problems.joined(separator: "\n"), style: .warning) }
        }
    }

    private static func addDestructiveConfirmation(to alert: NSAlert, title: String) {
        let action = alert.addButton(withTitle: title)
        action.hasDestructiveAction = true
        action.keyEquivalent = ""
        alert.addButton(withTitle: "Cancel").keyEquivalent = "\r"
    }

    /// "1 snippet", "3 snippets".
    nonisolated static func counted(_ n: Int, _ singular: String, plural: String? = nil) -> String {
        "\(n) \(n == 1 ? singular : plural ?? singular + "s")"
    }

    /// A heading followed by one "• item" per line, capped at `limit` with a "(+N more)" line.
    nonisolated static func bulleted(_ heading: String, _ items: [String], limit: Int = .max) -> String {
        let shown = items.prefix(limit).map { "• \($0)" }
        let more = items.count > limit ? ["(+\(items.count - limit) more)"] : []
        return ([heading] + shown + more).joined(separator: "\n")
    }

    /// Checkbox for an alert's accessory view; the help text is both its tooltip and its VoiceOver help.
    private static func checkbox(_ title: String, help: String) -> NSButton {
        let box = NSButton(checkboxWithTitle: title, target: nil, action: nil)
        box.toolTip = help
        box.setAccessibilityHelp(help)
        return box
    }

    /// Stacks accessory checkboxes vertically, sized to fit so long titles aren't clipped.
    private static func accessoryStack(_ views: [NSView]) -> NSStackView {
        let stack = NSStackView(views: views)
        stack.orientation = .vertical
        stack.alignment = .leading
        stack.spacing = 6
        stack.setAccessibilityLabel("Options")
        let size = stack.fittingSize
        stack.frame = NSRect(x: 0, y: 0, width: max(360, size.width), height: size.height)
        return stack
    }

    static func inform(_ message: String, detail: String = "", style: NSAlert.Style = .informational) {
        let alert = NSAlert()
        alert.messageText = message
        alert.informativeText = detail
        alert.alertStyle = style
        alert.runModal()
    }
}

/// "Check for Updates…" and the daily background check: alerts around UpdateChecker. One click on Install and Relaunch
/// downloads (if needed), verifies and installs (UpdateInstaller); a copy that can't replace itself gets the download in Finder.
@MainActor
enum UpdateFlow {
    static func actionTitle(_ state: UpdateChecker.State) -> String {
        switch state {
        case .checking: return "Checking for Updates…"
        case .downloading: return "Downloading Update…"
        case .downloaded: return "Install Update…"
        default: return "Check for Updates…"
        }
    }

    /// Enabled while idle, and when a background download is waiting to be installed.
    static func actionEnabled(_ state: UpdateChecker.State) -> Bool {
        if case .downloaded = state { return true }
        return state == .idle
    }

    static func run(_ updates: UpdateChecker) async {
        NSApp.activate()
        if case .downloaded = updates.state { return offerReady(updates) }
        guard updates.state == .idle else { return }
        await updates.check()
        switch updates.state {
        case .unverifiable:
            offerReleasesPage("Updates can't be verified in this build.", detail: "This copy of Keyloom has no update signing key, so it won't download anything. You can check the releases page yourself.")
        case .upToDate(let v):
            ArchiveTransfer.inform("Keyloom is up to date.", detail: "You have the latest version, \(v).")
        case .unsupported(let v, let min):
            ArchiveTransfer.inform("This update needs a newer macOS.", detail: "Keyloom \(v) needs macOS \(min) or later.", style: .warning)
        case .available:
            return offerReady(updates)
        case .failed(let m):
            offerReleasesPage("Couldn't check for updates.", detail: m, style: .warning)
        default:
            break
        }
        updates.reset()
    }

    /// Daily from AppDelegate. Silent unless a verified update was downloaded; the prompt waits until Keyloom is active,
    /// so it never pops up over another app while the user types.
    static func runAutomatically(_ updates: UpdateChecker) async {
        guard await updates.checkIfDue() else { return }
        if NSApp.isActive { return offerReady(updates) }
        for await _ in NotificationCenter.default.notifications(named: NSApplication.didBecomeActiveNotification) { break }
        if case .downloaded = updates.state { offerReady(updates) } // not already handled from the menu
    }

    /// One prompt for a found (`.available`) or already downloaded update: Install and Relaunch, or Later.
    private static func offerReady(_ updates: UpdateChecker) {
        guard let offered = updates.offered else { return updates.reset() }
        let (version, notes) = offered
        let installer = UpdateInstaller()
        let canInstall = installer.whyNotInstallable == nil
        let alert = NSAlert()
        alert.messageText = "Keyloom \(version) is available."
        alert.informativeText = String(notes.prefix(2000)) + (canInstall
            ? "\n\nKeyloom quits, replaces itself and opens again. The current version goes to the Trash, so you can put it back. Your snippets, settings and permissions are kept."
            : "")
        alert.addButton(withTitle: canInstall ? "Install and Relaunch" : "Download")
        alert.addButton(withTitle: "Later")
        guard alert.runModal() == .alertFirstButtonReturn else { return updates.reset() }
        Task {
            if case .available = updates.state { await updates.download() }
            defer { updates.reset() }
            guard case .downloaded(let file) = updates.state else {
                if case .failed(let m) = updates.state { ArchiveTransfer.inform("Couldn't download the update.", detail: m, style: .warning) }
                return
            }
            guard canInstall, file.pathExtension.lowercased() == "zip" else {
                return showInFinder(file, reason: canInstall ? "Only ZIP updates can be installed from inside Keyloom." : installer.whyNotInstallable)
            }
            // Checked before anything changes on disk, so a cancelled quit can't leave a replaced app running.
            if AppModel.shared.needsQuitConfirmation {
                return ArchiveTransfer.inform("Save or discard your changes first.", detail: "A snippet you're editing hasn't been saved. Save it, then choose Check for Updates… again.", style: .warning)
            }
            do {
                let app = try installer.install(zip: file, expectedVersion: version)
                WhatsNew.remember(version: version, notes: notes) // the new copy shows them once it opens
                try UpdateInstaller.relaunch(app)
                NSApp.terminate(nil)
            } catch {
                showInFinder(file, reason: "\(error)")
            }
        }
    }

    private static func showInFinder(_ file: URL, reason: String?) {
        NSWorkspace.shared.activateFileViewerSelecting([file])
        let manual = "It's selected in Finder. To update: quit Keyloom, move the current Keyloom.app to a backup folder, unzip the new one into its place and open it. macOS may ask you to allow the permissions again."
        ArchiveTransfer.inform(reason == nil ? "Download verified." : "Keyloom couldn't install the update itself.",
                               detail: reason.map { "\($0)\n\n\(manual)" } ?? manual, style: reason == nil ? .informational : .warning)
    }

    private static func offerReleasesPage(_ title: String, detail: String, style: NSAlert.Style = .informational) {
        let alert = NSAlert()
        alert.messageText = title
        alert.informativeText = detail
        alert.alertStyle = style
        alert.addButton(withTitle: "Open Releases Page")
        alert.addButton(withTitle: "OK")
        if alert.runModal() == .alertFirstButtonReturn { NSWorkspace.shared.open(UpdateChecker.releasesPage) }
    }
}
