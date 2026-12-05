import AppKit
import KeyloomAppModel
import KeyloomStorage
import SwiftUI

/// Settings → Sync. Off by default; all logic is in SyncCoordinator.
struct SyncSettingsView: View {
    @Environment(AppModel.self) private var model
    @State private var sheet: Sheet?
    @State private var code: String?            // a recovery code shown once (setup, rotation, removal)
    @State private var deviceToRemove: SyncPeer?
    @State private var confirmDisable = false
    @State private var busy = false

    enum Sheet: String, Identifiable { case setUp, join, conflicts; var id: String { rawValue } }

    var body: some View {
        let sync = model.sync
        Form {
            if sync.isEnabled, let s = sync.settings {
                Section("Status") {
                    LabeledContent("Folder") {
                        Button(s.folder) { NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: s.folder)]) }.buttonStyle(.link)
                    }
                    LabeledContent("This Mac", value: sync.deviceName)
                    LabeledContent("Last sync", value: s.lastSuccess.map { $0.formatted(date: .abbreviated, time: .shortened) } ?? "Never")
                    if let e = s.lastError { Label(e, systemImage: "exclamationmark.triangle").foregroundStyle(.orange).font(.callout) }
                    if !sync.hasKey { Label("The sync key isn't on this Mac. Disable sync and join again with the recovery code.", systemImage: "key").foregroundStyle(.orange) }
                    LabeledContent("Conflicts") {
                        HStack {
                            Text("\(sync.conflicts.count)").monospacedDigit()
                            if !sync.conflicts.isEmpty { Button("Resolve…") { sheet = .conflicts } }
                        }
                    }
                    HStack {
                        Button("Sync Now") { sync.requestSync() }.disabled(sync.isRunning)
                        if sync.isRunning { ProgressView().controlSize(.small).accessibilityLabel("Syncing") }
                    }
                }
                Section {
                    if sync.peers.isEmpty { Text("No other Macs have synced yet.").foregroundStyle(.secondary) }
                    ForEach(sync.peers, id: \.deviceID) { peer in
                        LabeledContent {
                            if peer.removed { Text("Removed").foregroundStyle(.secondary) } else {
                                Button("Remove…", role: .destructive) { deviceToRemove = peer }.buttonStyle(.borderless)
                                    .accessibilityLabel("Remove \(peer.name)…")
                            }
                        } label: {
                            Text(peer.name)
                            Text(peer.lastSeen.map { "Last seen \($0.formatted(date: .abbreviated, time: .shortened))" } ?? "Not seen yet")
                        }
                    }
                } header: { Text("Other Macs") } footer: {
                    Text("Removing a Mac stops reading its changes and replaces the key, so it can't read new ones. Enter the new recovery code on your other Macs.")
                        .font(.caption).foregroundStyle(.secondary)
                }
                Section {
                    Button("Show Recovery Code…") { code = sync.recoveryCode() }.disabled(!sync.hasKey)
                    Button("Replace Sync Key…") { keyOperation { try await sync.rotateKey() } }.disabled(busy)
                    Button("Turn Off Sync…", role: .destructive) { confirmDisable = true }
                }
            } else {
                Section {
                    Text("Keep your snippets in step across your Macs through a folder you choose, for example in iCloud Drive or Dropbox. Everything written there is end-to-end encrypted; the folder's provider sees only encrypted files.")
                    HStack {
                        Button("Set Up Sync…") { sheet = .setUp }
                        Button("Join from Another Mac…") { sheet = .join }
                    }
                } header: { Text("Sync is off") }
            }
            Section("What syncs") {
                Text("Snippets, folders and templates, and variables you mark Sync in Settings → Templates.")
                Text("Never: typed text, the clipboard, counters, sensitive variables, permissions or logs.")
                Text("Encryption protects the sync folder. The database on each Mac is protected by your macOS account and FileVault, as before. Sync runs only while Keyloom is open.")
                    .foregroundStyle(.secondary)
            }
            .font(.callout)
            if let e = sync.error { Label(e, systemImage: "exclamationmark.triangle.fill").foregroundStyle(.red).font(.caption) }
        }
        .formStyle(.grouped)
        .task { sync.refresh() }
        .sheet(item: $sheet) { which in
            switch which {
            case .setUp: SyncJoinSheet(join: false) { code = $0 }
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

    var body: some View {
        Form {
            LabeledContent("Folder") {
                HStack {
                    Text(folder?.path ?? "None").foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
                    Button("Choose…", action: choose)
                }
            }
            TextField("This Mac's name", text: $name)
            if join {
                SecureField("Recovery code", text: $recovery)
                Text("Find it on the other Mac in Settings → Sync → Show Recovery Code.").font(.caption).foregroundStyle(.secondary)
            }
            if let error { Label(error, systemImage: "exclamationmark.triangle.fill").foregroundStyle(.red).font(.caption) }
        }
        .formStyle(.grouped)
        .frame(width: 440)
        .toolbar {
            ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() }.keyboardShortcut(.cancelAction) }
            ToolbarItem(placement: .confirmationAction) {
                Button(join ? "Join" : "Set Up") { submit() }.keyboardShortcut(.defaultAction).disabled(folder == nil || (join && recovery.isEmpty))
            }
        }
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
            if join { try model.sync.join(folder: folder, recoveryCode: recovery, deviceName: name) }
            else { let code = try model.sync.setUp(folder: folder, deviceName: name); dismiss(); onCode(code); return }
            dismiss()
        } catch {
            self.error = UserMessage.text(for: error)
        }
    }
}

/// Shows a recovery code with a copy button and guidance. The code isn't kept by the view after it closes.
private struct RecoveryCodeSheet: View {
    let code: String
    @Environment(\.dismiss) private var dismiss
    @State private var copied = false

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Label("Recovery code", systemImage: "key.fill").font(.headline)
            Text(code).font(.title3.monospaced()).textSelection(.enabled).padding(8)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(.quaternary, in: RoundedRectangle(cornerRadius: 6))
                .accessibilityLabel("Recovery code \(code)")
            Text("Enter this code on each Mac you want to sync. Store it safely, like a password (for example in a password manager): anyone with it and access to the folder can read and change your synced snippets.")
                .fixedSize(horizontal: false, vertical: true)
            HStack {
                if copied { Label("Copied", systemImage: "checkmark").foregroundStyle(.secondary) }
                Spacer()
                Button("Copy") { copyConcealed(code); copied = true }
                Button("Done") { dismiss() }.keyboardShortcut(.defaultAction)
            }
        }
        .padding(20)
        .frame(width: 440)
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
                    VStack(alignment: .leading, spacing: 8) {
                        Text(c.kind.rawValue.capitalized).font(.caption).foregroundStyle(.secondary)
                        HStack(alignment: .top, spacing: 12) {
                            side("This Mac", c.local)
                            side("Other Mac", c.remote)
                        }
                        HStack {
                            Spacer()
                            Button("Keep Mine") { sync.resolve(c.id, .keepLocal) }
                            Button("Keep Theirs") { sync.resolve(c.id, .keepRemote) }
                            if c.canKeepBoth {
                                Button("Keep Both") { sync.resolve(c.id, .keepBoth) }
                                    .help("Keeps yours and adds theirs as a disabled copy with a conflict-… shortcut, to compare and merge by hand.")
                            }
                        }
                    }
                    .padding(.vertical, 6)
                }
            }
            if let e = sync.error { Label(e, systemImage: "exclamationmark.triangle.fill").foregroundStyle(.red).font(.caption).padding(.horizontal) }
            Text("Keep Both keeps your version and adds theirs as a disabled snippet with a conflict-… shortcut.")
                .font(.caption).foregroundStyle(.secondary).padding()
        }
        .frame(width: 640, height: 460)
        .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() }.keyboardShortcut(.defaultAction) } }
        .onExitCommand { dismiss() }
    }

    private func side(_ heading: String, _ s: ConflictItem.Side?) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(heading).font(.headline)
            if let s {
                Text(s.title).font(.body.monospaced())
                ForEach(Array(s.lines.enumerated()), id: \.offset) { Text($0.element).lineLimit(6).foregroundStyle(s.deleted ? .secondary : .primary) }
                Text("\(s.device), \(s.modifiedAt.formatted(date: .abbreviated, time: .shortened))").font(.caption).foregroundStyle(.secondary)
            } else {
                Text("Not on this Mac").foregroundStyle(.secondary)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .textSelection(.enabled)
    }
}
