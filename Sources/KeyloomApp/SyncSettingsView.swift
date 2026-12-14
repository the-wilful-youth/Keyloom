import AppKit
import KeyloomAppModel
import KeyloomStorage
import SwiftUI

/// Settings → Sync. Off by default; all logic is in SyncCoordinator.
struct SyncSettingsView: View {
    @Environment(AppModel.self) private var model
    @State private var sheet: Sheet?
    @State private var code: String?            // a recovery code shown once (setup, rotation, removal)
    @State private var setupCode: String?       // wait for the setup sheet to finish dismissing before showing this
    @State private var deviceToRemove: SyncPeer?
    @State private var confirmDisable = false
    @State private var busy = false

    enum Sheet: String, Identifiable { case setUp, join, conflicts; var id: String { rawValue } }

    var body: some View {
        let sync = model.sync
        SettingsPage(category: .sync) {
            if sync.isEnabled, let s = sync.settings {
                Section {
                    if let e = sync.error { InlineFeedback(e, tone: .error) }
                    SettingsRow(title: "Status") {
                        Self.statusChip(running: sync.isRunning, failed: sync.error != nil || s.lastError != nil, hasKey: sync.hasKey)
                    }
                    SettingsRow(title: "Storage location", description: "A folder your Macs share. Only encrypted files are written there.") {
                        Button(s.folder) { NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: s.folder)]) }
                            .buttonStyle(.link)
                            .help("Show in Finder")
                            .accessibilityLabel("Show sync folder in Finder: \(s.folder)")
                    }
                    SettingsRow(title: "This Mac") { Text(sync.deviceName).foregroundStyle(DesignColor.secondary) }
                    SettingsRow(title: "Last sync") {
                        HStack(spacing: DesignSpacing.small) {
                            Text(s.lastSuccess.map { $0.formatted(date: .abbreviated, time: .shortened) } ?? "Never")
                                .foregroundStyle(DesignColor.secondary)
                            Button("Sync Now") { sync.requestSync() }.disabled(sync.isRunning)
                        }
                    }
                    if let e = s.lastError { InlineFeedback(e, tone: .warning) }
                    SettingsRow(title: "Conflicts", description: sync.conflicts.isEmpty ? nil : "Choose which version to keep.") {
                        HStack(spacing: DesignSpacing.small) {
                            TintedChip(title: sync.conflicts.isEmpty ? "None" : "\(sync.conflicts.count)",
                                       symbol: sync.conflicts.isEmpty ? "checkmark.circle" : "exclamationmark.triangle",
                                       tint: sync.conflicts.isEmpty ? .systemGreen : .systemOrange)
                            if !sync.conflicts.isEmpty { Button("Resolve…") { sheet = .conflicts } }
                        }
                    }
                } header: { Text("Status") }
                Section {
                    if sync.peers.isEmpty { Text("No other Macs have synced yet.").foregroundStyle(DesignColor.secondary) }
                    ForEach(sync.peers, id: \.deviceID) { peer in
                        SettingsRow(title: peer.name,
                                    description: peer.lastSeen.map { "Last seen \($0.formatted(date: .abbreviated, time: .shortened))" } ?? "Not seen yet") {
                            if peer.removed { TintedChip(title: "Removed", symbol: "xmark.circle") } else {
                                Button("Remove…", role: .destructive) { deviceToRemove = peer }.buttonStyle(.borderless)
                                    .accessibilityLabel("Remove \(peer.name)…")
                                    .disabled(busy)
                            }
                        }
                    }
                } header: { Text("Connected Macs") } footer: {
                    Text("Removing a Mac stops reading its changes and replaces the key, so it can't read new ones. Enter the new recovery code on your other Macs.")
                        .font(DesignType.secondary).foregroundStyle(DesignColor.secondary)
                }
                Section {
                    if !sync.hasKey {
                        InlineFeedback("The sync key isn't on this Mac. Turn off sync, then join again with the recovery code.", tone: .warning)
                    }
                    Button("Show Recovery Code…") { code = sync.recoveryCode() }.disabled(!sync.hasKey)
                    Button("Replace Sync Key…") { keyOperation { try await sync.rotateKey() } }.disabled(busy)
                    Button("Turn Off Sync…", role: .destructive) { confirmDisable = true }.disabled(busy)
                } header: { Text("Sync key") }
            } else {
                Section {
                    if let e = sync.error { InlineFeedback(e, tone: .error) }
                    SettingsRow(title: "Status") {
                        TintedChip(title: "Off")
                    }
                    Text("Keep your snippets in step across your Macs through a folder in iCloud Drive (your Apple ID), Google Drive or Dropbox. Keyloom never signs in: the drive's own app moves the files. Everything written there is end-to-end encrypted; the folder's provider sees only encrypted files. Experimental: not part of the supported 1.0 features and not yet tested with real sync providers.")
                    HStack {
                        Button("Set Up Sync…") { sheet = .setUp }.prominentButton()
                        Button("Join from Another Mac…") { sheet = .join }.buttonStyle(.bordered)
                    }
                } header: { Text("Status") }
            }
            Section {
                Text("Snippets, folders and templates, and variables you mark Sync in Settings → Templates.")
                Text("Never: typed text, the clipboard, counters, sensitive variables, permissions or logs.")
                Text("Encryption protects the sync folder. The database on each Mac is protected by your macOS account and FileVault, as before. Sync runs only while Keyloom is open.")
                    .foregroundStyle(DesignColor.secondary)
            } header: { Text("What syncs") }
        }
        .disabled(model.isReplacingLocalData)
        .task { sync.refresh() }
        .sheet(item: $sheet, onDismiss: {
            if let setupCode {
                code = setupCode
                self.setupCode = nil
            }
        }) { which in
            switch which {
            case .setUp: SyncJoinSheet(join: false) { setupCode = $0 }
            case .join: SyncJoinSheet(join: true) { _ in }
            case .conflicts: ConflictSheet()
            }
        }
        .sheet(isPresented: Binding(get: { code != nil }, set: { if !$0 { code = nil } })) {
            RecoveryCodeSheet(code: code ?? "")
        }
        .confirmationDialog("Remove \(deviceToRemove?.name ?? "")?", isPresented: Binding(get: { deviceToRemove != nil }, set: { if !$0 { deviceToRemove = nil } })) {
            Button("Remove and Replace Key", role: .destructive) {
                if let id = deviceToRemove?.deviceID { keyOperation { try await sync.removeDevice(id) } }
            }
        } message: {
            Text("Its changes are ignored from now on, and a new recovery code is created. Enter it on every Mac you keep.")
        }
        .confirmationDialog("Turn off sync?", isPresented: $confirmDisable) {
            Button("Turn Off, Keep Key") { turnOff(forgetKey: false) }
            Button("Turn Off and Forget Key", role: .destructive) { turnOff(forgetKey: true) }
        } message: {
            Text("Your snippets stay on this Mac. Keeping the key lets you turn sync back on without the recovery code.")
        }
    }

    /// Error first, then a missing key, then a running pass; otherwise connected.
    static func statusChip(running: Bool, failed: Bool, hasKey: Bool) -> TintedChip {
        if failed { return TintedChip(title: "Error", symbol: "exclamationmark.triangle", tint: .systemRed) }
        if !hasKey { return TintedChip(title: "Key missing", symbol: "key", tint: .systemOrange) }
        if running { return TintedChip(title: "Syncing", symbol: "arrow.triangle.2.circlepath", tint: .systemBlue) }
        return TintedChip(title: "Connected", symbol: "checkmark.circle", tint: .systemGreen)
    }

    private func turnOff(forgetKey: Bool) {
        do { try model.sync.disable(forgetKey: forgetKey) } catch { model.sync.error = UserMessage.text(for: error) }
    }

    private func keyOperation(_ op: @escaping () async throws -> String) {
        busy = true
        Task {
            do { code = try await op() } catch { model.sync.error = UserMessage.text(for: error) }
            busy = false
        }
    }
}

/// Set up (new group) or join (recovery code). The folder comes from NSOpenPanel.
private struct SyncJoinSheet: View {
    let join: Bool
    let onCode: (String) -> Void
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    @State private var folder: URL?
    @State private var name = Host.current().localizedName ?? "Mac"
    @State private var recovery = ""
    @State private var error: String?
    private let cloud = CloudFolders.available()

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            PageHeader(title: join ? "Join Sync" : "Set Up Sync")
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding([.horizontal, .top], 20)
            form
        }
        .frame(width: 460)
        .toolbar {
            ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() }.keyboardShortcut(.cancelAction) }
            ToolbarItem(placement: .confirmationAction) {
                Button(join ? "Join" : "Set Up") { submit() }.keyboardShortcut(.defaultAction)
                    .prominentButton(enabled: folder != nil && !(join && recovery.isEmpty))
            }
        }
    }

    private var form: some View {
        Form {
            LabeledContent("Folder") {
                HStack {
                    Text(folder?.path ?? "None").foregroundStyle(DesignColor.secondary).lineLimit(1).truncationMode(.middle)
                    Button("Choose…", action: choose)
                }
            }
            if !cloud.isEmpty {
                LabeledContent("Or use") {
                    HStack {
                        ForEach(cloud, id: \.self) { location in
                            Button(location.name) { folder = location.url.appendingPathComponent(CloudFolders.syncFolderName) }
                                .help("Uses the “\(CloudFolders.syncFolderName)” folder in \(location.name). Choose the same on every Mac.")
                        }
                    }
                }
            }
            TextField("This Mac's name", text: $name)
            if join {
                SecureField("Recovery code", text: $recovery)
                Text("Find it on the other Mac in Settings → Sync → Show Recovery Code.").font(DesignType.secondary).foregroundStyle(DesignColor.secondary)
            }
            if let error { InlineFeedback(error, tone: .error) }
        }
        .formStyle(.grouped)
    }

    private func choose() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = false
        panel.canChooseDirectories = true
        panel.canCreateDirectories = true
        panel.message = "Choose a folder that your Macs share (for example in iCloud Drive)"
        if panel.runModal() == .OK { folder = panel.url }
    }

    private func submit() {
        guard let folder else { return }
        do {
            // A preset's "Keyloom Sync" folder may not exist yet on the first Mac.
            if !join, folder.lastPathComponent == CloudFolders.syncFolderName {
                try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
            }
            if join { try model.sync.join(folder: folder, recoveryCode: recovery, deviceName: name) }
            else { onCode(try model.sync.setUp(folder: folder, deviceName: name)) }
            dismiss()
        } catch {
            self.error = UserMessage.text(for: error)
        }
    }
}

/// Masked text and spoken label for a recovery code, so it isn't shown or read aloud until revealed.
enum RecoveryCodeDisplay {
    /// Letters and digits become bullets; separators stay, so the grouping is still visible.
    static func masked(_ code: String) -> String {
        String(code.map { $0.isLetter || $0.isNumber ? "•" : $0 })
    }

    static func text(_ code: String, revealed: Bool) -> String { revealed ? code : masked(code) }

    static func accessibilityLabel(_ code: String, revealed: Bool) -> String {
        revealed ? "Recovery code \(code)" : "Recovery code, hidden"
    }
}

/// Shows a recovery code, masked until the user chooses Show Code, with Copy and guidance.
/// The code isn't kept by the view after it closes.
private struct RecoveryCodeSheet: View {
    let code: String
    @Environment(\.dismiss) private var dismiss
    @State private var revealed = false

    var body: some View {
        VStack(alignment: .leading, spacing: DesignSpacing.medium) {
            Label("Recovery Code", systemImage: "key")
                .font(DesignType.sectionHeading)
                .accessibilityAddTraits(.isHeader)
            HStack(spacing: DesignSpacing.small) {
                Text(RecoveryCodeDisplay.text(code, revealed: revealed))
                    .font(.title3.monospaced())
                    .textSelection(.enabled) // while hidden, only bullets can be selected
                    .lineLimit(nil)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .accessibilityLabel(RecoveryCodeDisplay.accessibilityLabel(code, revealed: revealed))
                Button(revealed ? "Hide" : "Show Code") { revealed.toggle() }
            }
            .padding(DesignSpacing.medium)
            .containerSurface(DesignColor.inset)
            Text("Enter this code on each Mac you want to sync. Store it safely, like a password (for example in a password manager): anyone with it and access to the folder can read and change your synced snippets.")
                .font(DesignType.body)
                .fixedSize(horizontal: false, vertical: true)
            HStack {
                Spacer()
                CopyFeedbackButton(text: code)
                Button("Done") { dismiss() }.keyboardShortcut(.defaultAction).prominentButton()
            }
        }
        .padding(DesignSpacing.large)
        .frame(width: 460)
        .onExitCommand { dismiss() } // Esc closes it too
    }
}

/// Local vs remote, side by side, with Keep Mine / Keep Theirs / Keep Both.
private struct ConflictSheet: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        let sync = model.sync
        VStack(alignment: .leading, spacing: 0) {
            if sync.conflicts.isEmpty {
                ContentUnavailableView("No conflicts", systemImage: "checkmark.circle")
            } else {
                List(sync.conflicts) { c in
                    VStack(alignment: .leading, spacing: DesignSpacing.small) {
                        Text(c.kind.rawValue.capitalized).font(DesignType.secondary).foregroundStyle(DesignColor.secondary)
                        HStack(alignment: .top, spacing: DesignSpacing.medium) {
                            side("This Mac (Mine)", symbol: "laptopcomputer", c.local)
                            side("Other Mac (Theirs)", symbol: "desktopcomputer", c.remote)
                        }
                        HStack {
                            Spacer()
                            // Bordered, none default: neither side is the safer choice.
                            Button("Keep Mine") { sync.resolve(c.id, .keepLocal) }
                            Button("Keep Theirs") { sync.resolve(c.id, .keepRemote) }
                            if c.canKeepBoth {
                                Button("Keep Both") { sync.resolve(c.id, .keepBoth) }
                                    .help("Keeps yours and adds theirs as a disabled copy with a conflict-… shortcut, to compare and merge by hand.")
                            }
                        }
                        .buttonStyle(.bordered)
                    }
                    .padding(.vertical, DesignSpacing.small)
                }
            }
            if let e = sync.error { InlineFeedback(e, tone: .error).padding(.horizontal, DesignSpacing.standard).padding(.top, DesignSpacing.small) }
            Text("Keep Mine keeps this Mac's version. Keep Theirs takes the other Mac's. Keep Both keeps yours and adds theirs as a disabled snippet with a conflict-… shortcut.")
                .font(DesignType.secondary).foregroundStyle(DesignColor.secondary)
                .fixedSize(horizontal: false, vertical: true)
                .padding(DesignSpacing.standard)
        }
        .frame(width: 680, height: 480)
        .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() }.keyboardShortcut(.defaultAction) } }
        .onExitCommand { dismiss() }
    }

    private func side(_ heading: String, symbol: String, _ s: ConflictItem.Side?) -> some View {
        VStack(alignment: .leading, spacing: DesignSpacing.extraSmall) {
            Label(heading, systemImage: symbol).font(DesignType.sectionHeading).accessibilityAddTraits(.isHeader)
            if let s {
                Text(s.title).font(DesignType.shortcut)
                ForEach(Array(s.lines.enumerated()), id: \.offset) {
                    Text($0.element).lineLimit(6).foregroundStyle(s.deleted ? DesignColor.secondary : DesignColor.primary)
                }
                Text("\(s.device), \(s.modifiedAt.formatted(date: .abbreviated, time: .shortened))")
                    .font(DesignType.secondary).foregroundStyle(DesignColor.secondary)
            } else {
                Text("Not on this Mac").foregroundStyle(DesignColor.secondary)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(DesignSpacing.medium)
        .containerSurface()
        .textSelection(.enabled)
    }
}
