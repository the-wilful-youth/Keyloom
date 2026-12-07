import AppKit
import KeyloomAppModel
import SwiftUI

/// First-run guide: what Keyloom observes and stores, whether to start at login (the user's choice), then one screen
/// for both permissions. Never triggers permission prompts by itself except on explicit buttons.
struct OnboardingView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    @State private var step = 0
    @State private var startAtLogin = true

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Group {
                switch step {
                case 0: welcome
                case 1: agentStep
                default: permissionsStep
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            HStack {
                if step > 0 { Button("Back") { step -= 1 } }
                Spacer()
                if step < 2 {
                    Button("Continue") { advance() }.keyboardShortcut(.defaultAction)
                } else {
                    if !AgentMonitor.getStartedEnabled(model.agent.status) {
                        Button("Continue in Limited Mode") { finish() }.buttonStyle(.plain).foregroundStyle(.secondary)
                    }
                    Button("Get Started") { finish() }
                        .keyboardShortcut(.defaultAction)
                        .disabled(!AgentMonitor.getStartedEnabled(model.agent.status))
                }
            }
        }
        .padding(24)
        .frame(width: 520, height: 460)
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

    private var permissionsStep: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                Text("Allow access").font(.title.bold())
                Text("Keyloom needs two permissions for KeyloomAgent. You can turn them off anytime in System Settings.")
                    .foregroundStyle(.secondary)
                PermissionsPanel()
                if let note = AgentMonitor.limitedModeNote(postEventGranted: model.agent.postEventGranted),
                   !AgentMonitor.getStartedEnabled(model.agent.status) {
                    Text(note).font(.caption).foregroundStyle(.secondary)
                }
            }
        }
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
