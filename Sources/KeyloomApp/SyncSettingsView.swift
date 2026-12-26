import AppKit
import KeyloomAppModel
import KeyloomCloud
import KeyloomStorage
import SwiftUI

/// Settings → Sync. Off by default; all logic is in SyncCoordinator.
struct SyncSettingsView: View {
    @Environment(AppModel.self) private var model
    @State private var sheet: Sheet?
    @State private var deviceToRemove: SyncPeer?
    @State private var unlockPassword = ""
    @State private var confirmDisable = false
    @State private var busy = false

    enum Sheet: String, Identifiable { case setUp, join, conflicts, password; var id: String { rawValue } }

    var body: some View {
        let sync = model.sync
        SettingsPage(category: .sync) {
            if sync.isEnabled, let s = sync.settings {
                Section {
                    if let e = sync.error { InlineFeedback(e, tone: .error) }
                    SettingsRow(title: "Status") {
                        Self.statusChip(running: sync.isRunning, failed: sync.error != nil || s.lastError != nil, hasKey: sync.hasKey,
                                        needsPassword: sync.needsPassword)
                    }
                    if let account = CloudSync.displayName(s) {
                        SettingsRow(title: "Account", description: "Keyloom's own app folder in this account. Only encrypted files are written there; Keyloom can't see your other files.") {
                            Text(account).foregroundStyle(DesignColor.secondary).lineLimit(1).truncationMode(.middle)
                        }
                    } else {
                        SettingsRow(title: "Storage location", description: "A folder your Macs share. Only encrypted files are written there.") {
                            Button(s.folder) { NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: s.folder)]) }
                                .buttonStyle(.link)
                                .help("Show in Finder")
                                .accessibilityLabel("Show sync folder in Finder: \(s.folder)")
                        }
                    }
                    SettingsRow(title: "This Mac") { Text(sync.deviceName).foregroundStyle(DesignColor.secondary) }
                    SettingsRow(title: "Last sync") {
                        HStack(spacing: DesignSpacing.small) {
                            Text(s.lastSuccess.map { $0.formatted(date: .abbreviated, time: .shortened) } ?? "Never")
                                .foregroundStyle(DesignColor.secondary)
                            Button("Sync Now") { sync.requestSync() }.disabled(sync.isRunning)
                        }
                    }
                    if let e = s.lastError, !sync.needsPassword { InlineFeedback(e, tone: .warning) }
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
                                    .help(sync.hasPassword ? "" : "Set a sync password first.")
                                    .disabled(busy || !sync.hasPassword)
                            }
                        }
                    }
                } header: { Text("Connected Macs") } footer: {
                    Text("Removing a Mac ignores its changes. You then choose a new sync password, so it can't read new ones.")
                        .font(DesignType.secondary).foregroundStyle(DesignColor.secondary)
                }
                Section {
                    if !sync.hasKey {
                        InlineFeedback("Sync isn't set up on this Mac anymore. Turn off sync, then set it up again with your sync password.", tone: .warning)
                    } else if sync.needsPassword {
                        InlineFeedback("The sync password was changed on another device. Enter the new one to keep syncing.", tone: .warning)
                        HStack {
                            SecureField("Sync password", text: $unlockPassword).onSubmit(unlock)
                            Button("Continue", action: unlock).disabled(unlockPassword.isEmpty || busy)
                        }
                    } else if !sync.hasPassword {
                        InlineFeedback("Set a sync password so your other devices can join with it.", tone: .warning)
                    }
                    Button(sync.hasPassword ? "Change Sync Password…" : "Set Sync Password…") { sheet = .password }
                        .disabled(busy || !sync.hasKey)
                    Button("Turn Off Sync…", role: .destructive) { confirmDisable = true }.disabled(busy)
                } header: { Text("Sync password") } footer: {
                    Text("A new device needs only your \(s.provider == nil ? "sync folder" : "account") and this password. Neither Keyloom nor your storage provider can read your snippets without it. Forgot it? Choose Change Sync Password on any Mac that still syncs.")
                        .font(DesignType.secondary).foregroundStyle(DesignColor.secondary)
                }
            } else {
                Section {
                    if let e = sync.error { InlineFeedback(e, tone: .error) }
                    SettingsRow(title: "Status") {
                        TintedChip(title: "Off")
                    }
                    Text(CloudSync.providers.isEmpty
                         ? "Keep your snippets in step across your Macs through a folder in iCloud Drive (your Apple ID), Google Drive or Dropbox. Keyloom never signs in: the drive's own app moves the files. Everything is encrypted with your sync password; the folder's provider sees only encrypted files. Experimental: not part of the supported 1.0 features and not yet tested with real sync providers."
                         : "Sign in with the same account on each Mac, enter your sync password, and your snippets follow you. A shared folder works too. Everything is encrypted with your sync password. Experimental: not part of the supported 1.0 features.")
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
        .sheet(item: $sheet) { which in
            switch which {
            case .setUp: SyncJoinSheet(join: false)
            case .join: SyncJoinSheet(join: true)
            case .conflicts: ConflictSheet()
            case .password: SyncPasswordSheet()
            }
        }
        .confirmationDialog("Remove \(deviceToRemove?.name ?? "")?", isPresented: Binding(get: { deviceToRemove != nil }, set: { if !$0 { deviceToRemove = nil } })) {
            Button("Remove and Change Password…", role: .destructive) {
                if let id = deviceToRemove?.deviceID { remove(id) }
            }
        } message: {
            Text("Its changes are ignored from now on. Next, choose a new sync password so it can't read new changes; your other devices ask for it once.")
        }
        .confirmationDialog("Turn off sync?", isPresented: $confirmDisable) {
            // A group from before sync passwords keeps its key: without a password there'd be no way back in.
            Button("Turn Off Sync", role: .destructive) { turnOff(forgetKey: sync.hasPassword) }
        } message: {
            Text("Your snippets stay on this Mac. To turn sync back on, set it up again with your sync password.")
        }
    }

    /// Password needed first, then an error, a missing key, a running pass; otherwise connected.
    static func statusChip(running: Bool, failed: Bool, hasKey: Bool, needsPassword: Bool) -> TintedChip {
        if needsPassword { return TintedChip(title: "Password needed", symbol: "lock", tint: .systemOrange) }
        if failed { return TintedChip(title: "Error", symbol: "exclamationmark.triangle", tint: .systemRed) }
        if !hasKey { return TintedChip(title: "Key missing", symbol: "key", tint: .systemOrange) }
        if running { return TintedChip(title: "Syncing", symbol: "arrow.triangle.2.circlepath", tint: .systemBlue) }
        return TintedChip(title: "Connected", symbol: "checkmark.circle", tint: .systemGreen)
    }

    private func turnOff(forgetKey: Bool) {
        do { try model.sync.disable(forgetKey: forgetKey) } catch { model.sync.error = UserMessage.text(for: error) }
    }

    private func remove(_ id: String) {
        busy = true
        Task {
            do {
                try await model.sync.removeDevice(id)
                sheet = .password
            } catch { model.sync.error = UserMessage.text(for: error) }
            busy = false
        }
    }

    private func unlock() {
        guard !unlockPassword.isEmpty else { return }
        busy = true
        Task {
            do {
                try await model.sync.unlock(password: unlockPassword)
                unlockPassword = ""
            } catch { model.sync.error = UserMessage.text(for: error) }
            busy = false
        }
    }
}

/// Sets or changes the sync password. Changing it also replaces the group's key.
private struct SyncPasswordSheet: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    @State private var password = ""
    @State private var confirm = ""
    @State private var saving = false
    @State private var error: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            PageHeader(title: model.sync.hasPassword ? "Change Sync Password" : "Set Sync Password")
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding([.horizontal, .top], 20)
            Form {
                Section {
                    SecureField("New password", text: $password)
                    SecureField("Confirm password", text: $confirm)
                } footer: {
                    Text(PasswordRules.hint + " Your other devices ask for it once. Devices you removed can't read new changes.")
                        .font(DesignType.secondary).foregroundStyle(DesignColor.secondary)
                }
                if let error { InlineFeedback(error, tone: .error) }
            }
            .formStyle(.grouped)
        }
        .frame(width: 440)
        .toolbar {
            ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() }.keyboardShortcut(.cancelAction) }
            ToolbarItem(placement: .confirmationAction) {
                Button("Save") { save() }.keyboardShortcut(.defaultAction)
                    .prominentButton(enabled: !saving && PasswordRules.isValidNew(password, confirm: confirm))
            }
        }
    }

    private func save() {
        saving = true
        Task {
            defer { saving = false }
            do {
                try await model.sync.changePassword(password)
                dismiss()
            } catch {
                self.error = UserMessage.text(for: error)
            }
        }
    }
}

/// What a new sync password must be, shared by setup and change.
enum PasswordRules {
    static var hint: String {
        "Use at least \(SyncCoordinator.minimumPasswordLength) characters, and not one you use elsewhere. Keyloom can't recover it."
    }

    static func isValidNew(_ password: String, confirm: String) -> Bool {
        password.count >= SyncCoordinator.minimumPasswordLength && password == confirm
    }
}

/// Set up (new group, choose a password) or join (enter it). The folder comes from NSOpenPanel. Either way the
/// coordinator joins when the location already has a key file, so picking the "wrong" button still works.
private struct SyncJoinSheet: View {
    let join: Bool
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    @State private var folder: URL?
    /// A completed sign-in replaces the folder: (provider, account email).
    @State private var signedIn: (kind: CloudProvider.Kind, account: String)?
    @State private var signingIn: CloudProvider.Kind?
    @State private var signInTask: Task<Void, Never>?
    @State private var connecting = false
    @State private var name = Host.current().localizedName ?? "Mac"
    @State private var password = ""
    @State private var confirm = ""
    @State private var error: String?
    private let cloud = CloudFolders.available()
    private let providers = CloudSync.providers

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
                Button(signedIn != nil ? "Continue" : join ? "Join" : "Set Up") { submit() }.keyboardShortcut(.defaultAction)
                    .prominentButton(enabled: !connecting && (signedIn != nil || folder != nil)
                                     && (join ? !password.isEmpty : PasswordRules.isValidNew(password, confirm: confirm)))
            }
        }
    }

    private var form: some View {
        Form {
            if !providers.isEmpty {
                Section {
                    if let signedIn {
                        LabeledContent("Account") {
                            HStack {
                                Text(signedIn.account).foregroundStyle(DesignColor.secondary).lineLimit(1).truncationMode(.middle)
                                Button("Use a Folder Instead") { self.signedIn = nil }
                            }
                        }
                    } else {
                        ForEach(providers, id: \.kind) { p in
                            Button {
                                signIn(p)
                            } label: {
                                HStack {
                                    Label("Continue with \(p.kind == .oneDrive ? "Microsoft" : "Google")",
                                          systemImage: p.kind == .oneDrive ? "person.crop.square" : "person.crop.circle")
                                    Spacer()
                                    if signingIn == p.kind { ProgressView().controlSize(.small).accessibilityLabel("Waiting for sign-in") }
                                }
                            }
                            .disabled(signingIn != nil)
                            .help("Opens \(p.displayName) sign-in in your browser. Keyloom gets access to its own app folder only.")
                        }
                        if signingIn != nil {
                            Button("Cancel Sign-In") { signInTask?.cancel() }
                        }
                    }
                } header: {
                    Text("Sign in")
                } footer: {
                    Text("Use the same account on every device. Keyloom writes only encrypted files to its own private app folder there, and can't see your other files.")
                        .font(DesignType.secondary).foregroundStyle(DesignColor.secondary)
                }
            }
            if signedIn == nil {
            LabeledContent("Folder") {
                HStack {
                    Text(folder?.path ?? "None").foregroundStyle(DesignColor.secondary).lineLimit(1).truncationMode(.middle)
                    Button("Choose…", action: choose)
                }
            }
            if !cloud.isEmpty {
                LabeledContent("Or use") {
                    // Stacked: a row of buttons truncated every Google account to the same "Google…".
                    VStack(alignment: .trailing, spacing: DesignSpacing.small) {
                        ForEach(cloud, id: \.self) { location in
                            let target = location.url.appendingPathComponent(CloudFolders.syncFolderName)
                            Button {
                                folder = target
                            } label: {
                                Label(location.name, systemImage: folder == target ? "checkmark.circle.fill"
                                      : location.name.hasPrefix("iCloud") ? "icloud" : "externaldrive.connected.to.line.below")
                                    .lineLimit(1).truncationMode(.middle)
                            }
                            .help("Uses the “\(CloudFolders.syncFolderName)” folder in \(location.name). Choose the same on every Mac.")
                            .accessibilityAddTraits(folder == target ? .isSelected : [])
                        }
                    }
                }
            }
            }
            TextField("This Mac's name", text: $name)
            Section {
                SecureField(join ? "Sync password" : "Choose a sync password", text: $password)
                if !join { SecureField("Confirm password", text: $confirm) }
            } footer: {
                Text(join ? "The password you chose when you set up sync on your other device."
                     : PasswordRules.hint + " You'll enter it once on each other device.")
                    .font(DesignType.secondary).foregroundStyle(DesignColor.secondary)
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

    private func signIn(_ p: CloudProvider) {
        error = nil
        signingIn = p.kind
        signInTask = Task {
            defer { signingIn = nil }
            do {
                let creds = try await CloudSync.signIn(p) { url in DispatchQueue.main.async { NSWorkspace.shared.open(url) } }
                signedIn = (p.kind, creds.account)
                folder = nil
            } catch is CancellationError {
            } catch {
                self.error = UserMessage.text(for: error)
            }
        }
    }

    private func submit() {
        error = nil
        connecting = true
        Task {
            defer { connecting = false }
            do {
                if let signedIn {
                    _ = try await model.sync.connect(provider: signedIn.kind.rawValue, account: signedIn.account, password: password, deviceName: name)
                } else if let folder {
                    // A preset's "Keyloom Sync" folder may not exist yet on the first Mac.
                    if folder.lastPathComponent == CloudFolders.syncFolderName {
                        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
                    }
                    _ = try await model.sync.connect(folder: folder, password: password, deviceName: name)
                }
                dismiss()
            } catch {
                self.error = UserMessage.text(for: error)
            }
        }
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
