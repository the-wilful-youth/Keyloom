import AppKit
import KeyloomAppModel
import KeyloomCore
import KeyloomStorage
import SwiftUI

/// Settings tabs. Reserved, not shown until it works: sync (Phase 6); forms and workflows (Phase 5) extend `templates`.
enum SettingsTab: Hashable { case general, expansion, templates, agent, permissions, privacy, transfer, about }

struct SettingsView: View {
    @Environment(AppModel.self) private var model
    @State private var tab = SettingsTab.general

    var body: some View {
        TabView(selection: $tab) {
            GeneralSettings().tabItem { Label("General", systemImage: "gearshape") }.tag(SettingsTab.general)
            ExpansionSettings().tabItem { Label("Expansion", systemImage: "character.cursor.ibeam") }.tag(SettingsTab.expansion)
            TemplateSettings().tabItem { Label("Templates", systemImage: "curlybraces") }.tag(SettingsTab.templates)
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
            Section("How triggers work") {
                Text("Immediate shortcuts expand as soon as the last character is typed. If two shortcuts end the same way, the longer one wins.")
                Text("Delimiter shortcuts expand when followed by a space or punctuation at the start of a word. The space or punctuation is kept after the expansion. Return and Tab never trigger them.")
            }
            .font(.callout)
            if let error = agent.lastError { Text(error).foregroundStyle(.orange).font(.caption) }
        }
        .formStyle(.grouped)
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
                            Text(variable.value).lineLimit(1).foregroundStyle(.secondary)
                            Button(role: .destructive) { data.setVariable(variable.name, nil) } label: { Image(systemName: "minus.circle") }
                                .buttonStyle(.borderless).help("Remove variable")
                        }
                    }
                }
                HStack {
                    TextField("name", text: $newName).font(.body.monospaced())
                    TextField("value", text: $newValue)
                    Button("Add") { data.setVariable(newName, newValue); if data.error == nil { newName = ""; newValue = "" } }
                        .disabled(!TemplateData.isValidName(newName.trimmingCharacters(in: .whitespaces)))
                }
            } header: {
                Text("Variables")
            } footer: {
                Text("Use them in templates as {var:name} or {var:name|default}.").font(.caption).foregroundStyle(.secondary)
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

    var body: some View {
        let agent = model.agent
        Form {
            Section {
                PermissionRow(title: "Input Monitoring", detail: "Lets the agent see what you type so it can recognise shortcuts.",
                              granted: inputMonitoringGranted)
                Button("Open Input Monitoring Settings") { SystemSettingsLink.open(SystemSettingsLink.inputMonitoring) }
            }
            Section {
                PermissionRow(title: "Typing expansions", detail: "Lets the agent type the expansion for you (event posting).",
                              granted: agent.isRunning ? !agent.status.postEventDenied : nil)
                Button("Open Privacy & Security") { SystemSettingsLink.open(SystemSettingsLink.privacy) }
                Button("Ask macOS for Access") { Task { _ = await agent.requestPostEventAccess() } }
                    .disabled(!agent.canControl || !agent.status.postEventDenied)
            }
            Section {
                Text("Both permissions belong to “KeyloomAgent”, not to this app. To revoke them, turn KeyloomAgent off in System Settings → Privacy & Security; Keyloom stops expanding immediately or at the next start.")
                    .font(.caption).foregroundStyle(.secondary)
                Button("Show Welcome Guide") { openWindow(id: WindowID.onboarding) }
            }
        }
        .formStyle(.grouped)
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
        }
        .font(.callout)
        .formStyle(.grouped)
    }
}

private struct TransferSettings: View {
    var body: some View {
        Form {
            Section {
                Button("Import Snippets…") { ArchiveTransfer.runImport() }
                Text("Imports a Keyloom JSON export. Everything is checked first; if anything is invalid or conflicts, nothing is imported.")
                    .font(.caption).foregroundStyle(.secondary)
            }
            Section {
                Button("Export All Snippets…") { ArchiveTransfer.runExport() }
                Text("Exports are clear text, saved readable only by you.").font(.caption).foregroundStyle(.secondary)
            }
        }
        .formStyle(.grouped)
    }
}

private struct AboutSettings: View {
    var body: some View {
        let info = Bundle.main.infoDictionary
        VStack(spacing: 8) {
            Image(systemName: "keyboard").font(.system(size: 40)).foregroundStyle(.secondary).accessibilityHidden(true)
            Text("Keyloom").font(.title2.bold())
            Text("Version \(info?["CFBundleShortVersionString"] as? String ?? "?") (\(info?["CFBundleVersion"] as? String ?? "?"))")
                .foregroundStyle(.secondary)
            Text("A native, local-first text expander. No account, no network, no telemetry.")
                .multilineTextAlignment(.center)
        }
        .padding(30)
        .frame(maxWidth: .infinity)
    }
}
