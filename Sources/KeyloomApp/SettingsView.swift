import AppKit
import KeyloomAppModel
import KeyloomCore
import KeyloomStorage
import SwiftUI
import UniformTypeIdentifiers

/// Settings tabs.
enum SettingsTab: Hashable { case general, expansion, templates, sync, agent, permissions, privacy, transfer, about }

struct SettingsView: View {
    @Environment(AppModel.self) private var model
    @State private var tab = SettingsTab.general

    var body: some View {
        TabView(selection: $tab) {
            GeneralSettings().tabItem { Label("General", systemImage: "gearshape") }.tag(SettingsTab.general)
            ExpansionSettings().tabItem { Label("Expansion", systemImage: "character.cursor.ibeam") }.tag(SettingsTab.expansion)
            TemplateSettings().tabItem { Label("Templates", systemImage: "curlybraces") }.tag(SettingsTab.templates)
            SyncSettingsView().tabItem { Label("Sync", systemImage: "arrow.triangle.2.circlepath") }.tag(SettingsTab.sync)
            AgentSettings().tabItem { Label("Startup & Agent", systemImage: "power") }.tag(SettingsTab.agent)
            PermissionSettings().tabItem { Label("Permissions", systemImage: "lock.shield") }.tag(SettingsTab.permissions)
            PrivacySettings().tabItem { Label("Privacy", systemImage: "hand.raised") }.tag(SettingsTab.privacy)
            TransferSettings().tabItem { Label("Import & Export", systemImage: "arrow.up.arrow.down") }.tag(SettingsTab.transfer)
            AboutSettings().tabItem { Label("About", systemImage: "info.circle") }.tag(SettingsTab.about)
        }
        .frame(width: 560)
        .task {
            model.agent.refreshRegistration()
            model.settings.refreshOpenAtLogin()
            await model.agent.refreshDetails()
        }
    }
}

private struct GeneralSettings: View {
    @Environment(AppModel.self) private var model
    @State private var error: String?

    var body: some View {
        @Bindable var settings = model.settings
        Form {
            Toggle("Show Keyloom in the menu bar", isOn: $settings.showMenuBarIcon)
            Text(settings.showMenuBarIcon
                 ? "Closing the Keyloom window keeps Keyloom in the menu bar."
                 : "Closing the Keyloom window quits the app. Expansion keeps running either way.")
                .font(.caption).foregroundStyle(.secondary)
            Toggle("Open Keyloom in the menu bar at login", isOn: Binding(
                get: { settings.openAtLogin },
                set: { on in do { try settings.setOpenAtLogin(on) } catch { self.error = error.localizedDescription } }))
                .disabled(!settings.showMenuBarIcon)
            Text("This only affects the app. Expansion at login is under Startup & Agent.")
                .font(.caption).foregroundStyle(.secondary)
            if let error { Text(error).foregroundStyle(.red).font(.caption) }
        }
        .formStyle(.grouped)
    }
}

private struct ExpansionSettings: View {
    @Environment(AppModel.self) private var model
    @State private var exclusions = ExclusionsModel()

    var body: some View {
        @Bindable var settings = model.settings
        let agent = model.agent
        Form {
            Section {
                Toggle("Pause expansion", isOn: Binding(get: { agent.isPaused },
                                                        set: { on in Task { await agent.setPaused(on) } }))
                    .disabled(!agent.canControl)
                Text("While paused, Keyloom ignores typing completely. The setting is kept across restarts until you resume.")
                    .font(.caption).foregroundStyle(.secondary)
            }
            Section("New snippets") {
                Picker("Default trigger", selection: $settings.defaultTrigger) {
                    Text("Immediately when typed").tag(Trigger.immediate)
                    Text("After a space or punctuation").tag(Trigger.delimiter)
                }
            }
            Section {
                if exclusions.apps.isEmpty { Text("None").foregroundStyle(.secondary) }
                ForEach(exclusions.apps) { app in
                    LabeledContent(app.name) {
                        HStack {
                            Text(app.bundleID).font(.caption.monospaced()).foregroundStyle(.secondary)
                            Button(role: .destructive) { exclusions.remove(app) } label: { Image(systemName: "minus.circle") }
                                .buttonStyle(.borderless).help("Remove").accessibilityLabel("Stop excluding \(app.name)")
                        }
                    }
                }
                Button("Add App…", action: addApp)
                if let error = exclusions.error { Text(error).foregroundStyle(.red).font(.caption) }
            } header: {
                Text("Excluded apps")
            } footer: {
                Text("Keyloom never expands shortcuts while one of these apps is in front.").font(.caption).foregroundStyle(.secondary)
            }
            Section("How triggers work") {
                Text("Immediate shortcuts expand as soon as the last character is typed. If two shortcuts end the same way, the longer one wins.")
                Text("Delimiter shortcuts expand when followed by a space or punctuation at the start of a word. The space or punctuation is kept after the expansion. Return and Tab never trigger them.")
            }
            .font(.callout)
            if let error = agent.lastError { Text(error).foregroundStyle(.orange).font(.caption) }
        }
        .formStyle(.grouped)
        .task { exclusions.load() }
    }

    private func addApp() {
        let panel = NSOpenPanel()
        panel.allowedContentTypes = [.application]
        panel.directoryURL = URL(fileURLWithPath: "/Applications")
        panel.message = "Choose an app in which Keyloom should never expand"
        guard panel.runModal() == .OK, let url = panel.url else { return }
        if let app = ExclusionsModel.app(at: url) { exclusions.add(app) } else { exclusions.error = "That app has no bundle identifier." }
    }
}

private struct TemplateSettings: View {
    @State private var data = TemplateData()
    @State private var newName = ""
    @State private var newValue = ""

    var body: some View {
        Form {
            Section {
                ForEach(data.variables, id: \.name) { variable in
                    LabeledContent(variable.name) {
                        HStack {
                            Text(variable.sensitive ? "••••••" : variable.value).lineLimit(1).foregroundStyle(.secondary)
                                .accessibilityLabel(variable.sensitive ? "hidden value" : variable.value)
                            Toggle("Sensitive", isOn: Binding(get: { variable.sensitive },
                                                              set: { data.setFlags(variable.name, synced: variable.synced, sensitive: $0) }))
                                .toggleStyle(.checkbox).help("Masked here, and left out of exports and backups unless you include it")
                            Toggle("Sync", isOn: Binding(get: { variable.synced },
                                                         set: { data.setFlags(variable.name, synced: $0, sensitive: variable.sensitive) }))
                                .toggleStyle(.checkbox).help("Share this variable with your other Macs when sync is set up")
                            Button(role: .destructive) { data.setVariable(variable.name, nil) } label: { Image(systemName: "minus.circle") }
                                .buttonStyle(.borderless).help("Remove variable").accessibilityLabel("Remove \(variable.name)")
                        }
                    }
                }
                HStack {
                    TextField("name", text: $newName).font(.body.monospaced()).accessibilityLabel("New variable name")
                    TextField("value", text: $newValue).accessibilityLabel("New variable value")
                    Button("Add") { data.setVariable(newName, newValue); if data.error == nil { newName = ""; newValue = "" } }
                        .disabled(!TemplateData.isValidName(newName.trimmingCharacters(in: .whitespaces)))
                }
            } header: {
                Text("Variables")
            } footer: {
                Text("Use them in templates as {var:name} or {var:name|default}. Sensitive values are masked and stay out of exports unless you tick them.").font(.caption).foregroundStyle(.secondary)
            }
            Section {
                if data.counters.isEmpty {
                    Text("No counters yet. A template creates one the first time {counter:name} expands.").foregroundStyle(.secondary)
                }
                ForEach(data.counters, id: \.name) { counter in
                    LabeledContent(counter.name) {
                        HStack {
                            Text("last: \(counter.value)").monospacedDigit().foregroundStyle(.secondary)
                            Button("Reset") { data.setCounter(counter.name, nil) }.buttonStyle(.borderless)
                        }
                    }
                }
            } header: {
                Text("Counters")
            } footer: {
                Text("Reset makes the next expansion insert 1. Previews never change counters.").font(.caption).foregroundStyle(.secondary)
            }
            if let error = data.error { Text(error).foregroundStyle(.red).font(.caption) }
        }
        .formStyle(.grouped)
        .task { data.load() }
    }
}

private struct AgentSettings: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        let agent = model.agent
        Form {
            Section {
                Toggle("Start expansion automatically at login", isOn: Binding(
                    get: { agent.startsAtLogin }, set: { agent.setStartAtLogin($0) }))
                Text("Independent of starting or stopping it now: you can always start the agent manually below. It is separate from this app; quitting Keyloom doesn't stop it.")
                    .font(.caption).foregroundStyle(.secondary)
                if agent.loginStatus == .requiresApproval || agent.installStatus == .requiresApproval {
                    Label("Approve Keyloom in System Settings → General → Login Items.", systemImage: "exclamationmark.triangle")
                        .foregroundStyle(.orange)
                }
            }
            Section("Status") {
                LabeledContent("Agent", value: agent.summary)
                LabeledContent("Background job", value: agent.isInstalled ? "Installed" : "Not set up (starting the agent sets it up)")
                if let d = agent.details {
                    LabeledContent("Snippets loaded", value: "\(d.snippetCount)")
                    LabeledContent("Agent version", value: d.agentVersion)
                }
                if agent.isRunning { LabeledContent("Process ID", value: "\(agent.status.pid)") }
                if agent.status.crashLoop {
                    Text("The agent stopped itself after crashing repeatedly. Starting it again resets this.")
                        .font(.caption).foregroundStyle(.orange)
                }
            }
            Section {
                HStack {
                    Button("Start") { agent.start() }.disabled(agent.isRunning)
                    Button("Restart") { agent.restart() }.disabled(!agent.isRunning)
                    Button("Stop") { agent.stop() }.disabled(!agent.isRunning)
                }
            }
            if let error = agent.lastError { Text(error).foregroundStyle(.orange).font(.caption) }
        }
        .formStyle(.grouped)
    }
}

private struct PermissionSettings: View {
    @Environment(AppModel.self) private var model
    @Environment(\.openWindow) private var openWindow
    @State private var requestResult: String?
    @State private var requestingAccess = false
    @State private var checking = false

    var body: some View {
        let agent = model.agent
        Form {
            Section {
                PermissionRow(title: "Input Monitoring", detail: "Lets the agent see what you type so it can recognise shortcuts.",
                              granted: inputMonitoringGranted)
                Button("Open Input Monitoring Settings") { SystemSettingsLink.open(SystemSettingsLink.inputMonitoring) }
            }
            Section {
                PermissionRow(title: "Typing expansions", detail: "Lets the agent type the expansion for you. \(AgentMonitor.typingPermissionPane()).",
                              granted: agent.postEventGranted)
                Button("Open Privacy & Security") { SystemSettingsLink.open(SystemSettingsLink.privacy) }
                Button(requestingAccess ? (agent.isRunning ? "Asking macOS…" : "Starting the Agent…") : "Ask macOS for Access") {
                    requestingAccess = true
                    requestResult = nil
                    Task {
                        requestResult = await agent.requestPostEventAccess().message
                        requestingAccess = false
                    }
                }
                .disabled(requestingAccess || agent.postEventGranted == true)
                Button(checking ? "Checking…" : "Check Again") { checking = true; Task { await agent.checkAgain(); checking = false } }
                    .disabled(checking || requestingAccess)
                if let requestResult { Text(requestResult).font(.caption).textSelection(.enabled) }
                Text(TypingPermissionHelp.text).font(.caption).foregroundStyle(.secondary).textSelection(.enabled)
            }
            Section {
                Text("Both permissions belong to “KeyloomAgent”, not to this app. To revoke them, turn KeyloomAgent off in System Settings → Privacy & Security; Keyloom stops expanding immediately or at the next start.")
                    .font(.caption).foregroundStyle(.secondary)
                Button("Show Welcome Guide") { openWindow(id: WindowID.onboarding) }
            }
        }
        .formStyle(.grouped)
        .task { await model.agent.recheck() }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            Task { await model.agent.recheck() }
        }
    }

    private var inputMonitoringGranted: Bool? {
        if model.agent.status.inputMonitoringDenied { return false }
        return model.agent.isRunning ? true : nil
    }
}

struct PermissionRow: View {
    let title: String
    let detail: String
    /// nil = unknown (agent not running).
    let granted: Bool?

    var body: some View {
        HStack(alignment: .top) {
            Image(systemName: granted == true ? "checkmark.circle.fill" : granted == false ? "xmark.circle.fill" : "questionmark.circle")
                .foregroundStyle(granted == true ? .green : granted == false ? .red : .secondary)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text(title)
                Text(detail).font(.caption).foregroundStyle(.secondary)
            }
            Spacer()
            Text(granted == true ? "Allowed" : granted == false ? "Not allowed" : "Unknown until the agent runs")
                .font(.caption).foregroundStyle(.secondary)
        }
        .accessibilityElement(children: .combine)
    }
}

private struct PrivacySettings: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        Form {
            Section("What Keyloom observes") {
                Text("The background agent sees keystrokes system-wide, so it can recognise shortcuts. It keeps at most the last 66 characters you typed, in memory only, and clears them when you click, switch apps, press Return or move the cursor.")
            }
            Section("What Keyloom stores") {
                Text("Only your snippets, in a local database. Typed text is never written to disk or logged, and nothing is sent over the network: the agent contains no networking code.")
                LabeledContent("Database") {
                    Button(SnippetStore.defaultURL().path) {
                        NSWorkspace.shared.activateFileViewerSelecting([SnippetStore.defaultURL()])
                    }
                    .buttonStyle(.link)
                }
                Text("The database is readable only by your macOS account. It is not encrypted; FileVault protects it at rest. Other apps running as you can read it.")
                    .font(.caption).foregroundStyle(.secondary)
            }
            Section("Controls") {
                Toggle("Pause expansion", isOn: Binding(get: { model.agent.isPaused },
                                                        set: { on in Task { await model.agent.setPaused(on) } }))
                    .disabled(!model.agent.canControl)
                Button("Delete All Local Data…", role: .destructive) { ArchiveTransfer.runDeleteAll(model: model) }
                Text("Removes every snippet, variable, counter and kept backup from this Mac, after stopping the agent. Export first if you might want them back.")
                    .font(.caption).foregroundStyle(.secondary)
            }
        }
        .font(.callout)
        .formStyle(.grouped)
    }
}

private struct TransferSettings: View {
    @Environment(AppModel.self) private var model
    @State private var format: ImportFormat?
    @State private var exporting = false
    @State private var includeSensitive = false

    var body: some View {
        Form {
            Section {
                Picker("Format", selection: $format) {
                    Text("Detect automatically").tag(ImportFormat?.none)
                    Text("Keyloom JSON").tag(ImportFormat?.some(.keyloom))
                    Text("CSV").tag(ImportFormat?.some(.csv))
                    Text("TSV").tag(ImportFormat?.some(.tsv))
                    Text("Espanso YAML").tag(ImportFormat?.some(.espanso))
                    Text("macOS text replacements (plist)").tag(ImportFormat?.some(.macos))
                    Text("Text Blaze (not supported yet)").tag(ImportFormat?.some(.textblaze))
                }
                Button("Import Snippets…") { ArchiveTransfer.runImport(format: format) }
                Text("Everything is checked and previewed first, including templates that read the clipboard. If anything is invalid or conflicts, nothing is imported.")
                    .font(.caption).foregroundStyle(.secondary)
            } header: { Text("Import") }
            Section {
                Button("Export Snippets…") { exporting = true }
                Text("All, one folder or chosen snippets, as JSON or CSV. Exports are clear text, saved readable only by you.")
                    .font(.caption).foregroundStyle(.secondary)
            } header: { Text("Export") }
            Section {
                Button("Back Up Now…") { ArchiveTransfer.runBackup(includeSensitive: includeSensitive) }
                Toggle("Include sensitive variables", isOn: $includeSensitive)
                Button("Restore from Backup…") { ArchiveTransfer.runRestore(agent: model.agent) }
                Text("A backup is a complete copy of the database. Restoring replaces your library and keeps the current one next to it. Pausing expansion while restoring is recommended.")
                    .font(.caption).foregroundStyle(.secondary)
            } header: { Text("Backup") }
        }
        .formStyle(.grouped)
        .sheet(isPresented: $exporting) { ExportSheet() }
    }
}

/// Export choices: scope, format, opt-in variables (sensitive ones only when ticked) and counters.
private struct ExportSheet: View {
    @Environment(\.dismiss) private var dismiss
    @State private var library = SnippetLibrary(notifies: false)
    @State private var data = TemplateData(notifies: false)
    @State private var scope = 0
    @State private var folder: UUID?
    @State private var chosen = Set<UUID>()
    @State private var format = ArchiveService.ExportFormat.json
    @State private var variables = Set<String>()
    @State private var counters = false

    var body: some View {
        Form {
            Picker("Snippets", selection: $scope) {
                Text("All").tag(0)
                Text("One folder").tag(1)
                Text("Choose…").tag(2)
            }
            .pickerStyle(.segmented)
            if scope == 1 {
                Picker("Folder", selection: $folder) {
                    Text("Choose a folder").tag(UUID?.none)
                    ForEach(library.folders) { Text($0.name).tag(UUID?.some($0.id)) }
                }
            } else if scope == 2 {
                List(library.snippets, id: \.id, selection: $chosen) { s in
                    Text(s.shortcut).font(.body.monospaced()) + Text("  \(s.name)").foregroundStyle(.secondary)
                }
                .frame(height: 160)
            }
            Picker("Format", selection: $format) {
                Text("Keyloom JSON").tag(ArchiveService.ExportFormat.json)
                Text("CSV (snippets only)").tag(ArchiveService.ExportFormat.csv)
            }
            if format == .json {
                Section("Also include") {
                    ForEach(data.variables, id: \.name) { v in
                        Toggle(isOn: Binding(get: { variables.contains(v.name) },
                                             set: { if $0 { variables.insert(v.name) } else { variables.remove(v.name) } })) {
                            Text("Variable \(v.name)") + Text(v.sensitive ? "  (sensitive)" : "").foregroundStyle(.orange)
                        }
                    }
                    Toggle("Counters", isOn: $counters)
                }
            }
        }
        .formStyle(.grouped)
        .frame(width: 440)
        .toolbar {
            ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() }.keyboardShortcut(.cancelAction) }
            ToolbarItem(placement: .confirmationAction) {
                Button("Export…") {
                    let target: ArchiveService.ExportScope = scope == 1 ? .folder(folder!) : scope == 2 ? .snippets(chosen) : .all
                    dismiss()
                    ArchiveTransfer.runExport(scope: target, format: format, variables: variables, counters: counters)
                }
                .keyboardShortcut(.defaultAction)
                .disabled((scope == 1 && folder == nil) || (scope == 2 && chosen.isEmpty))
            }
        }
        .onAppear {
            library.open()
            data.load()
        }
        .onDisappear { library.close() }
    }
}

private struct AboutSettings: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        let info = Bundle.main.infoDictionary
        VStack(spacing: 8) {
            Image(systemName: "keyboard").font(.system(size: 40)).foregroundStyle(.secondary).accessibilityHidden(true)
            Text("Keyloom").font(.title2.bold())
            Text("Version \(info?["CFBundleShortVersionString"] as? String ?? "?") (\(info?["CFBundleVersion"] as? String ?? "?"))")
                .foregroundStyle(.secondary)
            Text("A native, local-first text expander. No account, no telemetry. The network is used only when you check for updates.")
                .multilineTextAlignment(.center)
            Button("Check for Updates…") { Task { await UpdateFlow.run(model.updates) } }
                .disabled(model.updates.state != .idle)
        }
        .padding(30)
        .frame(maxWidth: .infinity)
    }
}
