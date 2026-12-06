import AppKit
import KeyloomAppModel
import KeyloomIPC
import SwiftUI

/// First-run guide: what Keyloom observes and stores, the two permissions (why, how to grant and revoke), and whether
/// to start at login (the user's choice). Never triggers permission prompts by itself except on explicit buttons, and
/// never re-prompts for a denied permission.
struct OnboardingView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    @State private var step = 0
    @State private var startAtLogin = true
    @State private var postRequestResult: String?
    @State private var requestingAccess = false
    @State private var checking = false

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Group {
                switch step {
                case 0: welcome
                case 1: agentStep
                case 2: inputMonitoringStep
                default: postingStep
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            HStack {
                if step > 0 { Button("Back") { step -= 1 } }
                Spacer()
                Text("Step \(step + 1) of 4").font(.caption).foregroundStyle(.secondary)
                Spacer()
                if step < 3 {
                    Button("Continue") { advance() }.keyboardShortcut(.defaultAction)
                } else {
                    Button(model.agent.postEventGranted == false ? "Finish in Limited Mode" : "Done") { finish() }
                        .keyboardShortcut(.defaultAction)
                }
            }
        }
        .padding(24)
        .frame(width: 520, height: 440)
        // Returning from System Settings: show what the running agent reports now (no timers).
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            Task { await model.agent.recheck() }
        }
    }

    private var welcome: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Welcome to Keyloom").font(.largeTitle.bold())
            Text("Type a short abbreviation like ;sig anywhere, and Keyloom replaces it with your text.")
            Label("A small background agent watches typing for your shortcuts. It keeps only the last few characters, in memory, and clears them constantly.", systemImage: "eye")
            Label("Typed text is never saved, logged or sent anywhere. Keyloom has no network access.", systemImage: "lock")
            Label("Only your snippets are stored, in a local database on this Mac.", systemImage: "internaldrive")
        }
    }

    private var agentStep: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Background agent").font(.title.bold())
            Text("Expansion is handled by KeyloomAgent, a separate lightweight process. It keeps working when this window or the Keyloom app is closed.")
            Toggle("Start expansion automatically at login", isOn: $startAtLogin)
            Text("You can change this anytime in Settings → Startup & Agent. Either way you can start, stop and pause expansion from the menu bar.")
                .font(.caption).foregroundStyle(.secondary)
        }
    }

    private var inputMonitoringStep: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Allow Input Monitoring").font(.title.bold())
            Text("macOS asks once whether KeyloomAgent may monitor input. Keyloom needs this to recognise shortcuts as you type.")
            PermissionRow(title: "Input Monitoring", detail: "System Settings → Privacy & Security → Input Monitoring → KeyloomAgent",
                          granted: imGranted)
            HStack {
                Button("Open Input Monitoring Settings") { SystemSettingsLink.open(SystemSettingsLink.inputMonitoring) }
                Button("I've Allowed It — Start Agent") { model.agent.start() }
                    .disabled(model.agent.isRunning)
            }
            Text("To revoke later, turn KeyloomAgent off in the same list.").font(.caption).foregroundStyle(.secondary)
        }
    }

    private var postingStep: some View {
        ScrollView { VStack(alignment: .leading, spacing: 12) {
            Text("Allow typing expansions").font(.title.bold())
            Text("To replace a shortcut, KeyloomAgent types the expansion for you. Without this, Keyloom recognises shortcuts but can't insert text.")
            PermissionRow(title: "Typing expansions", detail: "\(AgentMonitor.typingPermissionPane()) → KeyloomAgent",
                          granted: model.agent.postEventGranted)
            HStack {
                Button(requestingAccess ? (model.agent.isRunning ? "Asking macOS…" : "Starting the Agent…") : "Ask macOS for Access") {
                    requestingAccess = true
                    postRequestResult = nil
                    Task {
                        postRequestResult = await model.agent.requestPostEventAccess().message
                        requestingAccess = false
                    }
                }
                .disabled(requestingAccess || model.agent.postEventGranted == true)
                Button("Open Privacy & Security") { SystemSettingsLink.open(SystemSettingsLink.privacy) }
                Button(checking ? "Checking…" : "Check Again") { checking = true; Task { await model.agent.checkAgain(); checking = false } }
                    .disabled(checking || requestingAccess)
            }
            if let postRequestResult { Text(postRequestResult).font(.caption).textSelection(.enabled) }
            Text(TypingPermissionHelp.text).font(.caption).foregroundStyle(.secondary).textSelection(.enabled)
            if let note = AgentMonitor.limitedModeNote(postEventGranted: model.agent.postEventGranted) {
                Text(note).font(.caption).foregroundStyle(.orange)
            }
        } }
        .task { await model.agent.recheck() }
    }

    private var imGranted: Bool? {
        if model.agent.status.inputMonitoringDenied { return false }
        return model.agent.isRunning ? true : nil
    }

    private func advance() {
        if step == 1 {
            // The user's choice about login. Either way the agent job is set up and started now (manual start).
            model.agent.setStartAtLogin(startAtLogin)
            if !model.agent.isRunning { model.agent.start() }
        }
        step += 1
    }

    private func finish() {
        model.settings.onboardingCompleted = true
        dismiss()
    }
}

/// The typing-permission steps for this macOS version, with this bundle's agent path for the "+" route.
enum TypingPermissionHelp {
    static var text: String {
        AgentMonitor.typingPermissionHelp(agentPath: AgentIPC.embeddedAgent(inApp: Bundle.main.bundleURL).path)
    }
}
