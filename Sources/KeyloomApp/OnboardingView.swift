import AppKit
import KeyloomAppModel
import KeyloomCore
import SwiftUI

/// First-run guide: what Keyloom observes and stores, whether to start at login (the user's choice), then one screen
/// for both permissions. Never triggers permission prompts by itself except on explicit buttons.
struct OnboardingView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    @State private var step = 0
    @State private var startAtLogin = true

    var body: some View {
        let agent = model.agent
        let limitedModeReason = Self.limitedModeReason(
            agent.status, inputMonitoring: agent.rowState(.inputMonitoring), textExpansion: agent.rowState(.textExpansion)
        )
        let getStartedEnabled = limitedModeReason == nil
        VStack(spacing: 0) {
            VStack(alignment: .leading, spacing: DesignSpacing.standard) {
                VStack(alignment: .leading, spacing: DesignSpacing.extraSmall) {
                    if step == 0 {
                        Image(nsImage: BrandBlock.appIcon)
                            .resizable()
                            .frame(width: 64, height: 64)
                            .shadow(color: .black.opacity(0.18), radius: 8, y: 4)
                            .accessibilityHidden(true)
                            .padding(.bottom, DesignSpacing.small)
                    }
                    Text(Self.stepLabel(step))
                        .font(DesignType.secondary)
                        .foregroundStyle(DesignColor.secondary)
                    Text(Self.titles[min(step, 2)]).font(DesignType.windowHeading)
                        .accessibilityAddTraits(.isHeader)
                }
                ScrollView {
                    VStack(alignment: .leading, spacing: DesignSpacing.medium) {
                        switch step {
                        case 0: welcome
                        case 1: agentStep
                        default:
                            if let reason = limitedModeReason {
                                InlineFeedback(reason, tone: .information)
                            }
                            if let error = agent.lastError {
                                InlineFeedback("\(error) Check the agent in Settings → Background Agent, or continue in Limited Mode.", tone: .error)
                            }
                            permissionsStep
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
                .id(step)
            }
            .padding(DesignSpacing.extraLarge)
            ActionBar {
                if step > 0 { Button("Back") { step -= 1 }.buttonStyle(.bordered) }
            } trailing: {
                if step < 2 {
                    Button(Self.advanceTitle(step, agentRunning: agent.isRunning)) { advance() }
                        .prominentButton().keyboardShortcut(.defaultAction)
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
        .background { WindowMaterial(material: .underWindowBackground) }
    }

    static let titles = ["Welcome to Keyloom", "Background agent", "Allow access"]
    static func stepLabel(_ step: Int) -> String { "Step \(min(step, 2) + 1) of 3" }
    static func advanceTitle(_ step: Int, agentRunning: Bool = false) -> String {
        step == 1 && !agentRunning ? "Start Agent and Continue" : "Continue"
    }

    static func limitedModeReason(
        _ status: AgentStatus, inputMonitoring: AgentMonitor.PermissionRowState,
        textExpansion: AgentMonitor.PermissionRowState
    ) -> String? {
        if status.crashLoop { return "Expansion stopped after repeated crashes. Open Settings → Background Agent for recovery options." }
        if inputMonitoring == .checking || textExpansion == .checking {
            return "Checking the agent’s permissions. You can continue in Limited Mode while Keyloom checks."
        }
        if inputMonitoring != .active {
            return "Keyloom isn’t recognising shortcuts yet. Check Input Monitoring below."
        }
        if textExpansion != .active {
            return "Keyloom can detect shortcuts but needs Text Expansion access to insert snippets."
        }
        if !AgentMonitor.getStartedEnabled(status) {
            return "Expansion is still unavailable. Check the agent in Settings → Background Agent."
        }
        if status.paused { return "Expansion is paused. Resume it from the Keyloom menu bar." }
        if status.secureInputActive { return "Expansion is temporarily unavailable while Secure Input is on." }
        return nil
    }

    private var welcome: some View {
        VStack(alignment: .leading, spacing: DesignSpacing.medium) {
            Text("A few keys. Endless possibilities.").font(.title3).foregroundStyle(DesignColor.secondary)
            Text("Type a short abbreviation like ;sig anywhere, and Keyloom replaces it with your text.")
            info("A small background agent watches typing for your shortcuts. It keeps at most the last 66 characters, in memory only, and clears them constantly.", symbol: "eye")
            info("Typed text is never saved, logged or sent anywhere. The expansion agent has no networking code.", symbol: "lock")
            info("Your snippet library is stored in a local database on this Mac.", symbol: "internaldrive")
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
            Image(systemName: symbol)
                .font(DesignType.icon)
                .foregroundStyle(DesignColor.secondary)
                .frame(width: 22, height: 22)
                .accessibilityHidden(true)
        }
    }

    private var permissionsStep: some View {
        VStack(alignment: .leading, spacing: DesignSpacing.medium) {
            Text("Keyloom needs two permissions for KeyloomAgent. You can turn them off anytime in System Settings.")
                .foregroundStyle(DesignColor.secondary)
            PermissionsPanel()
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
