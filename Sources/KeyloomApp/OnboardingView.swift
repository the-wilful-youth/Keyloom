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
        let getStartedEnabled = AgentMonitor.getStartedEnabled(model.agent.status)
        VStack(spacing: 0) {
            VStack(alignment: .leading, spacing: DesignSpacing.standard) {
                VStack(alignment: .leading, spacing: DesignSpacing.extraSmall) {
                    if step == 0 {
                        Image(nsImage: BrandBlock.appIcon)
                            .resizable()
                            .frame(width: 64, height: 64)
                            .accessibilityHidden(true)
                            .padding(.bottom, DesignSpacing.small)
                    }
                    Text(Self.stepLabel(step))
                        .font(DesignType.secondary)
                        .foregroundStyle(DesignColor.secondary)
                    Text(Self.titles[min(step, 2)]).font(DesignType.windowHeading)
                        .accessibilityAddTraits(.isHeader)
                }
                Group {
                    switch step {
                    case 0: welcome
                    case 1: agentStep
                    default: permissionsStep
                    }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                // Directly above the buttons, outside the scroll view, so it isn't scrolled away.
                if step == 2, let note = AgentMonitor.limitedModeNote(postEventGranted: model.agent.postEventGranted),
                   !getStartedEnabled {
                    InlineFeedback(note, tone: .information)
                }
            }
            .padding(DesignSpacing.extraLarge)
            ActionBar {
                if step > 0 { Button("Back") { step -= 1 }.buttonStyle(.bordered) }
            } trailing: {
                if step < 2 {
                    Button(Self.advanceTitle(step)) { advance() }.prominentButton().keyboardShortcut(.defaultAction)
                } else {
                    if !getStartedEnabled {
                        Button("Continue in Limited Mode") { finish() }.buttonStyle(.bordered).keyboardShortcut(.defaultAction) // Get Started is disabled
                    }
                    Button("Get Started") { finish() }
                        .prominentButton(enabled: getStartedEnabled)
                        .keyboardShortcut(getStartedEnabled ? .defaultAction : nil)
                }
            }
        }
        .frame(width: 540, height: 480)
    }

    static let titles = ["Welcome to Keyloom", "Background agent", "Allow access"]
    static func stepLabel(_ step: Int) -> String { "Step \(min(step, 2) + 1) of 3" }
    static func advanceTitle(_ step: Int) -> String { step == 1 ? "Start Agent and Continue" : "Continue" }

    private var welcome: some View {
        VStack(alignment: .leading, spacing: DesignSpacing.medium) {
            Text("A few keys. Endless possibilities.").font(.title3).foregroundStyle(DesignColor.secondary)
            Text("Type a short abbreviation like ;sig anywhere, and Keyloom replaces it with your text.")
            info("A small background agent watches typing for your shortcuts. It keeps at most the last 66 characters, in memory only, and clears them constantly.", symbol: "eye")
            info("Typed text is never saved, logged or sent anywhere. The expansion agent has no networking code. The app goes online only when you check for updates.", symbol: "lock")
            info("Only your snippets are stored, in a local database on this Mac.", symbol: "internaldrive")
        }
    }

    private var agentStep: some View {
        VStack(alignment: .leading, spacing: DesignSpacing.medium) {
            Text("Expansion is handled by KeyloomAgent, a separate lightweight process. It keeps working when this window or the Keyloom app is closed.")
            Toggle("Start expansion automatically at login", isOn: $startAtLogin)
            Text("You can change this anytime in Settings → Background Agent. Either way you can start, stop and pause expansion from the menu bar.")
                .font(DesignType.secondary).foregroundStyle(DesignColor.secondary)
        }
    }

    private func info(_ text: String, symbol: String) -> some View {
        Label {
            Text(text).fixedSize(horizontal: false, vertical: true)
        } icon: {
            Image(systemName: symbol).foregroundStyle(DesignColor.secondary).frame(width: 24)
        }
    }

    private var permissionsStep: some View {
        VStack(alignment: .leading, spacing: DesignSpacing.medium) {
            Text("Keyloom needs two permissions for KeyloomAgent. You can turn them off anytime in System Settings.")
                .foregroundStyle(DesignColor.secondary)
            ScrollView { PermissionsPanel() }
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
