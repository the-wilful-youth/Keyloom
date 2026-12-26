import AppKit
import KeyloomAppModel
import KeyloomCore
import KeyloomStorage
import SwiftUI
import UniformTypeIdentifiers

/// Settings categories, in sidebar order. The raw value is what `@AppStorage` remembers.
enum SettingsCategory: String, CaseIterable, Identifiable {
    case general, appearance, expansion, templates, permissions, agent, sync, privacy, data, about

    static let storageKey = "settings.category"

    var id: Self { self }

    var title: String {
        switch self {
        case .general: return "General"
        case .appearance: return "Appearance"
        case .expansion: return "Expansion"
        case .templates: return "Templates"
        case .permissions: return "Permissions"
        case .agent: return "Background Agent"
        case .sync: return "Sync"
        case .privacy: return "Privacy"
        case .data: return "Data & Backups"
        case .about: return "About"
        }
    }

    /// The page subtitle (SPEC §4.2). About has a hero instead.
    var subtitle: String? {
        switch self {
        case .general: return "Choose how Keyloom opens and where it appears."
        case .appearance: return "Choose how Keyloom looks on your Mac."
        case .expansion: return "Control when shortcuts expand and where Keyloom stays quiet."
        case .templates: return "Manage the variables and counters your templates use."
        case .permissions: return "The two macOS permissions the expansion agent needs."
        case .agent: return "The separate process that expands your shortcuts."
        case .sync: return "Experimental: keep snippets in step across your Macs."
        case .privacy: return "What Keyloom observes, what it stores, and what it never does."
        case .data: return "Import, export, back up and restore your snippets."
        case .about: return nil
        }
    }

    var symbol: String {
        switch self {
        case .general: return "gearshape.fill"
        case .appearance: return "circle.lefthalf.filled"
        case .expansion: return "keyboard.fill"
        case .templates: return "curlybraces"
        case .permissions: return "checkmark.shield.fill"
        case .agent: return "bolt.fill"
        case .sync: return "arrow.triangle.2.circlepath"
        case .privacy: return "hand.raised.fill"
        case .data: return "externaldrive.fill"
        case .about: return "info.circle.fill"
        }
    }

    var tint: Color {
        switch self {
        case .general: return Color(nsColor: .systemGray)
        case .appearance: return Color(nsColor: .systemBlue)
        case .expansion: return Color(nsColor: .systemTeal)
        case .templates: return Color(nsColor: .systemPurple)
        case .permissions: return Color(nsColor: .systemGreen)
        case .agent: return Color(nsColor: .systemOrange)
        case .sync: return Color(nsColor: .systemCyan)
        case .privacy: return Color(nsColor: .systemIndigo)
        case .data: return Color(nsColor: .systemBlue)
        case .about: return Color(nsColor: .systemGray)
        }
    }
}

struct SettingsView: View {
    static let windowTitle = "Keyloom Settings"

    @Environment(AppModel.self) private var model
    // An unknown stored value falls back to General.
    @AppStorage(SettingsCategory.storageKey) private var category = SettingsCategory.general
    @ScaledMetric(relativeTo: .body) private var preferredSidebarWidth = 220.0

    var body: some View {
        NavigationSplitView(columnVisibility: .constant(.all)) {
            List(SettingsCategory.allCases, selection: Binding(get: { category }, set: { if let new = $0 { category = new } })) { item in
                SettingsSidebarRowView(title: item.title, symbol: item.symbol, tint: item.tint, isSelected: category == item)
                    .listRowInsets(EdgeInsets(top: 1, leading: 6, bottom: 1, trailing: 6))
                    .listRowSeparator(.hidden)
                    .listRowBackground(Color.clear)
                    .tag(item)
            }
            .listStyle(.sidebar)
            .scrollContentBackground(.hidden)
            .background { SidebarSelectionSuppressor() }
            .environment(\.sidebarRowSize, model.settings.interfaceDensity.sidebarRowSize)
            // Keep the M2 proportions at the default size. If the column is narrow or labels scale, let them wrap.
            .navigationSplitViewColumnWidth(min: 220, ideal: min(max(preferredSidebarWidth, 220), 320), max: 320)
            .toolbar(removing: .sidebarToggle)
        } detail: {
            // Also set on the detail (SPEC §6.3 fallback) so a category name can never take over the window title.
            detail.navigationTitle(Self.windowTitle)
        }
        .navigationTitle(Self.windowTitle)
        .frame(width: 960, height: 640)
        .environment(\.interfaceDensity, model.settings.interfaceDensity) // root view only, never App.body
        .task {
            model.agent.refreshRegistration()
            model.settings.refreshOpenAtLogin()
            await model.agent.refreshDetails()
        }
    }

    @ViewBuilder private var detail: some View {
        switch category {
        case .general: GeneralSettings()
        case .appearance: AppearanceSettings()
        case .expansion: ExpansionSettings()
        case .templates: TemplateSettings()
        case .permissions: PermissionSettings()
        case .agent: AgentSettings()
        case .sync: SyncSettingsView()
        case .privacy: PrivacySettings { category = .expansion }
        case .data: TransferSettings()
        case .about: AboutSettings()
        }
    }
}

private struct SettingsSidebarRowView: View {
    let title: String
    let symbol: String
    let tint: Color
    let isSelected: Bool
    @State private var isHovered = false

    var body: some View {
        HStack(spacing: DesignSpacing.small) {
            SidebarGlassIcon(symbol: symbol, tint: tint, isSelected: isSelected)
            Text(title)
                .font(isSelected ? DesignType.listTitle : DesignType.body)
                .foregroundStyle(isSelected ? DesignColor.primary : DesignColor.primary.opacity(0.88))
                .lineLimit(nil)
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 0)
        }
        .padding(.horizontal, 8)
        .padding(.vertical, 4)
        .background { SidebarGlassRowBackground(isSelected: isSelected, isHovered: isHovered) }
        .contentShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
        .onHover { isHovered = $0 }
    }
}

private struct GeneralSettings: View {
    @Environment(AppModel.self) private var model
    @State private var error: String?

    var body: some View {
        @Bindable var settings = model.settings
        SettingsPage(category: .general) {
            Section("Menu bar") {
                SettingsRow(title: "Show Keyloom in the menu bar",
                            description: settings.showMenuBarIcon
                                ? "Closing the Keyloom window keeps Keyloom in the menu bar."
                                : "Closing the Keyloom window quits the app. Expansion keeps running either way.") {
                    Toggle("Show Keyloom in the menu bar", isOn: $settings.showMenuBarIcon).labelsHidden()
                }
                SettingsRow(title: "Open Keyloom in the menu bar at login",
                            description: "This only affects the app. Expansion at login is under Background Agent.") {
                    Toggle("Open Keyloom in the menu bar at login", isOn: Binding(
                        get: { settings.openAtLogin },
                        set: { on in do { try settings.setOpenAtLogin(on) } catch { self.error = error.localizedDescription } }))
                        .labelsHidden()
                        .disabled(!settings.showMenuBarIcon)
                }
                if let error { InlineFeedback(error, tone: .error) }
            }
        }
    }
}

private struct AppearanceSettings: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        @Bindable var settings = model.settings
        SettingsPage(category: .appearance) {
            Section {
                SectionHeading("App Appearance", description: "Select a preferred appearance for Keyloom.")
                HStack(spacing: DesignSpacing.medium) {
                    ForEach(AppAppearance.allCases, id: \.self) { appearance in
                        AppearanceTile(appearance: appearance, isSelected: settings.appearance == appearance) {
                            settings.appearance = appearance
                            appearance.apply(to: NSApplication.shared) // applied here, not via a scene onChange (keeps App.body unobserved)
                        }
                    }
                }
                .accessibilityElement(children: .contain)
                .accessibilityLabel("App Appearance")
                InlineFeedback(settings.appearance.selectionNote, tone: .information)
                    .padding(DesignSpacing.small)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .containerSurface(DesignColor.inset)
            }
            Section {
                SettingsRow(title: "Accent Colour",
                            description: "Keyloom follows the accent colour chosen in System Settings → Appearance.") {
                    HStack(spacing: DesignSpacing.small) {
                        RoundedRectangle(cornerRadius: DesignRadius.chip, style: .continuous).fill(Color.accentColor)
                            .frame(width: 28, height: 28).accessibilityHidden(true)
                        Text("System Accent").foregroundStyle(.secondary)
                    }
                }
            }
            Section {
                SettingsRow(title: "Interface Density",
                            description: "Control the amount of spacing and information in the interface.") {
                    Picker("Interface Density", selection: $settings.interfaceDensity) {
                        ForEach(InterfaceDensity.allCases, id: \.self) { Text($0.title).tag($0) }
                    }
                    .pickerStyle(.segmented)
                    .labelsHidden()
                    .fixedSize()
                }
            }
        }
    }
}

private struct ExpansionSettings: View {
    @Environment(AppModel.self) private var model
    @State private var exclusions = ExclusionsModel()

    var body: some View {
        @Bindable var settings = model.settings
        let agent = model.agent
        SettingsPage(category: .expansion) {
            Section("Pause") {
                SettingsRow(title: "Pause expansion",
                            description: "While paused, Keyloom ignores typing completely. The setting is kept across restarts until you resume.") {
                    Toggle("Pause expansion", isOn: Binding(get: { agent.isPaused },
                                                            set: { on in Task { await agent.setPaused(on) } }))
                        .labelsHidden()
                        .disabled(!agent.canControl)
                }
            }
            Section("Feedback") {
                SettingsRow(title: "Play sound after expansion",
                            description: "Plays macOS's short acknowledgment sound whenever a snippet finishes expanding.") {
                    Toggle("Play sound after expansion", isOn: $settings.playExpansionSound)
                        .labelsHidden()
                }
            }
            Section("New snippets") {
                SettingsRow(title: "Default trigger") {
                    Picker("Default trigger", selection: $settings.defaultTrigger) {
                        Text("Immediately when typed").tag(Trigger.immediate)
                        Text("After a space or punctuation").tag(Trigger.delimiter)
                    }
                    .labelsHidden()
                }
            }
            Section {
                if exclusions.apps.isEmpty { Text("None").foregroundStyle(.secondary) }
                ForEach(exclusions.apps) { app in
                    LabeledContent(app.name) {
                        HStack {
                            Text(app.bundleID).font(DesignType.secondary.monospaced()).foregroundStyle(.secondary)
                            Button(role: .destructive) { exclusions.remove(app) } label: {
                                Image(systemName: "minus.circle")
                                    .font(DesignType.icon)
                                    .foregroundStyle(.secondary)
                            }
                                .buttonStyle(.borderless).help("Remove").accessibilityLabel("Stop excluding \(app.name)")
                        }
                    }
                }
                HStack {
                    Button("Add App…", action: addApp)
                    Button("Restore Default Exclusions") { exclusions.restoreDefaults() }
                        .help("Adds the password apps Keyloom excludes by default back to this list")
                }
                .buttonStyle(.bordered)
                if let error = exclusions.error { InlineFeedback(error, tone: .error) }
            } header: {
                Text("Excluded apps")
            } footer: {
                caption("Keyloom never expands shortcuts while one of these apps is in front. Elsewhere, it also stops while macOS Secure Input is on, which many (not all) password fields turn on.")
            }
            Section("How triggers work") {
                Text("Immediate shortcuts expand as soon as the last character is typed. If two shortcuts end the same way, the longer one wins.")
                Text("Delimiter shortcuts expand when followed by a space or punctuation at the start of a word. The space or punctuation is kept after the expansion. Return and Tab never trigger them.")
            }
        }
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
    @State private var counterToReset: String?
    @State private var variableToRemove: String?

    var body: some View {
        SettingsPage(category: .templates) {
            Section {
                ForEach(data.variables, id: \.name) { variable in
                    LabeledContent(variable.name) {
                        HStack {
                            Text(variable.sensitive ? "••••••" : variable.value).lineLimit(1).foregroundStyle(.secondary)
                                .accessibilityLabel(variable.sensitive ? "hidden value" : variable.value)
                            Toggle("Sensitive", isOn: Binding(get: { variable.sensitive },
                                                              set: { data.setFlags(variable.name, synced: variable.synced, sensitive: $0) }))
                                .toggleStyle(.checkbox).accessibilityLabel("Sensitive, \(variable.name)").help("Masked here, and left out of exports and backups unless you include it")
                            Toggle("Sync", isOn: Binding(get: { variable.synced },
                                                         set: { data.setFlags(variable.name, synced: $0, sensitive: variable.sensitive) }))
                                .toggleStyle(.checkbox).accessibilityLabel("Sync, \(variable.name)").help("Share this variable with your other Macs when sync is set up")
                            Button(role: .destructive) { variableToRemove = variable.name } label: {
                                Image(systemName: "minus.circle")
                                    .font(DesignType.icon)
                                    .foregroundStyle(.secondary)
                            }
                                .buttonStyle(.borderless).help("Remove variable").accessibilityLabel("Remove \(variable.name)")
                        }
                    }
                }
                LabeledContent("Add variable") {
                    HStack(spacing: DesignSpacing.small) {
                        TextField("New variable name", text: $newName, prompt: Text("name"))
                            .font(.body.monospaced()).frame(width: 140).accessibilityLabel("New variable name")
                        TextField("New variable value", text: $newValue, prompt: Text("value"))
                            .accessibilityLabel("New variable value")
                        Button("Add") { data.setVariable(newName, newValue); if data.error == nil { newName = ""; newValue = "" } }
                            .buttonStyle(.bordered)
                            .disabled(!TemplateData.isValidName(newName.trimmingCharacters(in: .whitespaces)))
                    }
                    .labelsHidden()
                }
            } header: {
                Text("Variables")
            } footer: {
                caption("Use them in templates as {var:name} or {var:name|default}. Sensitive values are masked and stay out of exports unless you tick them.")
            }
            Section {
                if data.counters.isEmpty {
                    Text("No counters yet. A template creates one the first time {counter:name} expands.").foregroundStyle(.secondary)
                }
                ForEach(data.counters, id: \.name) { counter in
                    LabeledContent(counter.name) {
                        HStack {
                            Text("last: \(counter.value)").monospacedDigit().foregroundStyle(.secondary)
                            Button("Reset…") { counterToReset = counter.name }.buttonStyle(.borderless)
                        }
                    }
                }
            } header: {
                Text("Counters")
            } footer: {
                caption("Reset makes the next expansion insert 1. Previews never change counters.")
            }
            if let error = data.error { Section { InlineFeedback(error, tone: .error) } }
        }
        .task { data.load() }
        .confirmationDialog("Reset counter “\(counterToReset ?? "")”?", isPresented: presented($counterToReset),
                            presenting: counterToReset) { name in
            Button("Reset", role: .destructive) { data.setCounter(name, nil) }
            Button("Cancel", role: .cancel) {}
        } message: { _ in
            Text("The next expansion inserts 1. Numbers already used may be repeated.")
        }
        .confirmationDialog("Remove variable “\(variableToRemove ?? "")”?", isPresented: presented($variableToRemove),
                            presenting: variableToRemove) { name in
            Button("Remove", role: .destructive) { data.setVariable(name, nil) }
            Button("Cancel", role: .cancel) {}
        } message: { _ in
            Text("Templates that use it insert their default, or fail if they have none. This can't be undone.")
        }
    }
}

private struct AgentSettings: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        let agent = model.agent
        SettingsPage(category: .agent) {
            Section("Startup") {
                SettingsRow(title: "Start expansion automatically at login",
                            description: "Independent of starting or stopping it now: you can always start the agent manually below. It is separate from this app; quitting Keyloom doesn't stop it.") {
                    Toggle("Start expansion automatically at login", isOn: Binding(
                        get: { agent.startsAtLogin }, set: { agent.setStartAtLogin($0) }))
                        .labelsHidden()
                        .disabled(model.isReplacingLocalData)
                }
                if agent.loginStatus == .requiresApproval || agent.installStatus == .requiresApproval {
                    InlineFeedback("Approve Keyloom in System Settings → General → Login Items.", tone: .warning)
                }
            }
            Section("Status") {
                SettingsRow(title: "Agent", description: agent.summary) {
                    StatusIndicator(state: InterfaceStatus(agent: agent.status, lifecycle: agent.agentState), style: .chip)
                }
                LabeledContent("Background job", value: agent.isInstalled ? "Installed" : "Not set up (starting the agent sets it up)")
                if let d = agent.details {
                    LabeledContent("Snippets loaded", value: "\(d.snippetCount)")
                    LabeledContent("Agent version", value: d.agentVersion)
                }
                if agent.isRunning { LabeledContent("Process ID", value: "\(agent.status.pid)") }
                if agent.status.crashLoop {
                    InlineFeedback("The agent stopped itself after crashing repeatedly. Starting it again resets this.", tone: .warning)
                }
            }
            Section("Controls") {
                HStack {
                    Button("Start") { agent.start() }.prominentButton(enabled: !agent.isRunning && !model.isReplacingLocalData)
                    Button("Restart") { agent.restart() }.buttonStyle(.bordered).disabled(!agent.isRunning || model.isReplacingLocalData)
                    Button("Stop…") { AgentStopConfirmation.run(agent) }.buttonStyle(.bordered).disabled(!agent.isRunning)
                }
                if let error = agent.lastError { InlineFeedback(error, tone: .warning) }
            }
        }
    }
}

private struct PermissionSettings: View {
    @Environment(\.openWindow) private var openWindow

    var body: some View {
        SettingsPage(category: .permissions) {
            Section {
                PermissionsPanel()
            } header: {
                Text("Agent permissions")
            } footer: {
                caption("Both permissions belong to “KeyloomAgent”, not to this app. To revoke them, turn KeyloomAgent off in System Settings → Privacy & Security.")
            }
            Section("Welcome guide") {
                SettingsRow(title: "Welcome guide", description: "Walk through setup again.") {
                    Button("Show Welcome Guide") { openWindow(id: WindowID.onboarding) }
                }
            }
        }
    }
}

private struct PrivacySettings: View {
    /// Selects the Expansion category, where the single Pause expansion control lives.
    let showExpansion: () -> Void

    var body: some View {
        SettingsPage(category: .privacy) {
            Section {
                Text("The background agent sees keystrokes system-wide, so it can recognise shortcuts. It keeps at most the last 66 characters you typed, in memory only, and clears them when you click, switch apps, press Return or move the cursor.")
            } header: {
                Text("What Keyloom observes")
            } footer: {
                caption("Keyloom never expands while macOS Secure Input is on, which many (not all) password fields turn on, or while an excluded app is in front.")
            }
            Section {
                Text("Only your snippets, in a local database. Typed text is never written to disk or logged, and nothing is sent over the network: the agent contains no networking code.")
            } header: {
                Text("What Keyloom stores")
            } footer: {
                caption("The database is readable only by your macOS account. It is not encrypted; FileVault protects it at rest. Other apps running as you can read it.")
            }
            Section("Controls") {
                SettingsRow(title: "Pause expansion", description: "Pause and excluded apps are in Expansion.") {
                    Button("Show Expansion Settings", action: showExpansion)
                }
            }
        }
    }
}

private struct TransferSettings: View {
    @Environment(AppModel.self) private var model
    @State private var format: ImportFormat?
    @State private var exporting = false
    @State private var includeSensitive = false
    @State private var pendingExport: ExportRequest?

    var body: some View {
        SettingsPage(category: .data) {
            if let operation = model.dataOperation {
                Section {
                    ProgressView(ArchiveTransfer.progressTitle(operation)).controlSize(.small)
                }
            }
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
                    .disabled(model.dataOperation != nil)
            } header: {
                Text("Import")
            } footer: {
                caption("Everything is checked and previewed first, including templates that read the clipboard. If anything is invalid or conflicts, nothing is imported.")
            }
            Section {
                Button("Export Snippets…") { exporting = true }
                    .disabled(model.dataOperation != nil)
            } header: {
                Text("Export")
            } footer: {
                caption("All, one folder or chosen snippets, as JSON or CSV. Exports are clear text, saved readable only by you.")
            }
            Section {
                Button("Back Up Now…") { ArchiveTransfer.runBackup(includeSensitive: includeSensitive) }
                    .disabled(model.dataOperation != nil)
                Toggle("Include sensitive variables", isOn: $includeSensitive)
                Button("Restore from Backup…") { ArchiveTransfer.runRestore(model: model) }
                    .disabled(model.dataOperation != nil)
            } header: {
                Text("Backup")
            } footer: {
                caption("Restoring stops the expansion agent, replaces your library and keeps the previous database next to it.")
            }
            AutoBackupSection()
            Section {
                LabeledContent("Database") {
                    Button(SnippetStore.defaultURL().path) {
                        NSWorkspace.shared.activateFileViewerSelecting([SnippetStore.defaultURL()])
                    }
                    .buttonStyle(.link)
                }
            } header: { Text("Location") }
            Section {
                Button("Delete All Local Data…", role: .destructive) { ArchiveTransfer.runDeleteAll(model: model) }
                    .buttonStyle(.bordered)
                    .disabled(model.dataOperation != nil)
            } header: {
                Text("Remove data")
            } footer: {
                caption("Removes every snippet, variable, counter and kept backup from this Mac, after stopping the agent. Export first if you might want them back.")
            }
        }
        .sheet(isPresented: $exporting, onDismiss: {
            guard let request = pendingExport else { return }
            pendingExport = nil
            ArchiveTransfer.runExport(scope: request.scope, format: request.format,
                                      variables: request.variables, counters: request.counters)
        }) { ExportSheet { pendingExport = $0 } }
    }
}

/// Scheduled backups: frequency, folder, how many to keep, and the last result.
private struct AutoBackupSection: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        @Bindable var settings = model.settings
        Section {
            Picker("Back up automatically", selection: Binding(
                get: { settings.autoBackupFrequency },
                set: { frequency in
                    if frequency != .off, settings.autoBackupFolder == nil { ArchiveTransfer.chooseAutoBackupFolder(settings) }
                    guard frequency == .off || settings.autoBackupFolder != nil else { return } // no folder chosen: stay off
                    settings.autoBackupFrequency = frequency
                    Task { await model.runAutoBackupIfDue() }
                })) {
                ForEach(BackupFrequency.allCases, id: \.self) { Text($0.title).tag($0) }
            }
            if settings.autoBackupFrequency != .off {
                LabeledContent("Folder") {
                    HStack {
                        if let folder = settings.autoBackupFolder {
                            Button(folder) { NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: folder)]) }
                                .buttonStyle(.link).lineLimit(1).truncationMode(.middle)
                                .help("Show in Finder")
                        }
                        Button("Change…") { ArchiveTransfer.chooseAutoBackupFolder(settings) }
                    }
                }
                Stepper("Keep the last \(settings.autoBackupKeep)", value: $settings.autoBackupKeep, in: AutoBackup.keepRange)
                LabeledContent("Last automatic backup",
                               value: settings.lastAutoBackup?.formatted(date: .abbreviated, time: .shortened) ?? "Never")
                if let error = model.autoBackupError { InlineFeedback(error, tone: .warning) }
            }
        } header: {
            Text("Automatic backups")
        } footer: {
            caption("Runs while Keyloom is open, including from the menu bar. Older automatic backups are deleted; other files in the folder are never touched. Sensitive variables are left out. A folder in iCloud Drive or Google Drive keeps copies off this Mac.")
        }
    }
}

private struct ExportRequest {
    let scope: ArchiveService.ExportScope
    let format: ArchiveService.ExportFormat
    let variables: Set<String>
    let counters: Bool
}

/// Export choices: scope, format, opt-in variables (sensitive ones only when ticked) and counters.
private struct ExportSheet: View {
    let onExport: (ExportRequest) -> Void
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
        VStack(alignment: .leading, spacing: 0) {
            PageHeader(title: "Export Snippets", subtitle: "Exports are clear text, saved readable only by you.")
                .padding([.horizontal, .top], 20)
            exportForm
        }
        .frame(width: 460)
        .toolbar {
            ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() }.keyboardShortcut(.cancelAction) }
            ToolbarItem(placement: .confirmationAction) {
                Button("Export…") {
                    if scope == 1 && folder == nil { return }
                    let target: ArchiveService.ExportScope
                    if scope == 1, let folder { target = .folder(folder) }
                    else if scope == 2 { target = .snippets(chosen) }
                    else { target = .all }
                    onExport(ExportRequest(scope: target, format: format, variables: variables, counters: counters))
                    dismiss()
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

    private var exportForm: some View {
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
    }
}

struct AboutSettings: View {
    @Environment(AppModel.self) private var model
    @AppStorage(UpdateChecker.automaticChecksKey) private var automaticUpdates = true

    /// "Version 1.0.0-beta.2 (22)": the full SemVer, including any prerelease, plus the build number.
    static func versionLine(version: String, build: String?) -> String {
        "Version \(version)" + (build.map { " (\($0))" } ?? "")
    }

    var body: some View {
        Form {
            Section {
                HStack(spacing: 20) {
                    Image(nsImage: Brand.appIcon) // bundle artwork; applicationIconImage can be generic in unregistered builds
                        .resizable().frame(width: 96, height: 96).accessibilityHidden(true)
                    VStack(alignment: .leading, spacing: DesignSpacing.extraSmall) {
                        Text("Keyloom").font(DesignType.windowHeading).accessibilityAddTraits(.isHeader)
                        Text("A few keys. Endless possibilities.").foregroundStyle(.secondary)
                        Text(Self.versionLine(version: UpdateChecker.bundleVersion(),
                                              build: Bundle.main.object(forInfoDictionaryKey: "CFBundleVersion") as? String))
                            .font(DesignType.secondary)
                            .foregroundStyle(.secondary)
                            .textSelection(.enabled)
                    }
                }
                .padding(.vertical, DesignSpacing.small)
            }
            Section("About Keyloom") {
                Text("A native, local-first text expander. No account needed, no telemetry. The network is used only to check for updates and, if you set it up, for sign-in sync.")
                    .fixedSize(horizontal: false, vertical: true)
                LabeledContent("Licence", value: "Apache License 2.0")
                SettingsRow(title: "Check for updates automatically",
                            description: automaticUpdates
                                ? "Once a day. When there's an update, Keyloom downloads and verifies it, then asks before installing."
                                : "Keyloom checks only when you ask.") {
                    Toggle("Check for updates automatically", isOn: $automaticUpdates).labelsHidden()
                }
                SettingsRow(title: "Updates", description: "Signed and verified before anything is installed.") {
                    Button(UpdateFlow.actionTitle(model.updates.state)) { Task { await UpdateFlow.run(model.updates) } }
                        .disabled(!UpdateFlow.actionEnabled(model.updates.state))
                }
            }
        }
        .formStyle(.grouped)
        .scrollContentBackground(.hidden)
        .contentMargins(.top, 20, for: .scrollContent)
        .background { WindowMaterial(material: .underWindowBackground) }
    }
}

extension SettingsPage {
    /// The page for `category`, with its title and subtitle from the category.
    init(category: SettingsCategory, @ViewBuilder content: () -> Content) {
        self.init(title: category.title, subtitle: category.subtitle, content: content)
    }
}

/// A section footer in the type ramp's secondary style.
private func caption(_ text: String) -> some View {
    Text(text).font(DesignType.secondary).foregroundStyle(DesignColor.secondary)
}

/// Shows a dialog while `item` is set, and clears it when the dialog closes.
private func presented(_ item: Binding<String?>) -> Binding<Bool> {
    Binding(get: { item.wrappedValue != nil }, set: { if !$0 { item.wrappedValue = nil } })
}
