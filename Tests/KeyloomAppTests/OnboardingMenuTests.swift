import KeyloomAppModel
import KeyloomCore
import Testing
@testable import KeyloomApp

@Suite @MainActor
struct OnboardingMenuTests {
    @Test func stepLabelsAndTitles() {
        #expect((0..<3).map(OnboardingView.stepLabel) == ["Step 1 of 3", "Step 2 of 3", "Step 3 of 3"])
        #expect(OnboardingView.titles.count == 3)
        #expect(OnboardingView.advanceTitle(0) == "Continue")
        #expect(OnboardingView.advanceTitle(1) == "Start Agent and Continue")
        #expect(OnboardingView.advanceTitle(1, agentRunning: true) == "Continue")
    }

    @Test func quitFootnoteOnlyWhileAgentRuns() {
        #expect(MenuBarContent.quitFootnote(agentRunning: true) == "The expansion agent stays running after quitting")
        #expect(MenuBarContent.quitFootnote(agentRunning: false) == nil)
    }

    @Test func onboardingOnlyOffersGetStartedForWorkingExpansion() {
        let ready = AgentStatus(pid: 7, running: true)
        #expect(OnboardingView.limitedModeReason(ready, inputMonitoring: .active, textExpansion: .active) == nil)
        #expect(OnboardingView.limitedModeReason(ready, inputMonitoring: .checking, textExpansion: .active)?.contains("Checking") == true)
        #expect(OnboardingView.limitedModeReason(ready, inputMonitoring: .notAllowed, textExpansion: .active)?.contains("Input Monitoring") == true)
        #expect(OnboardingView.limitedModeReason(ready, inputMonitoring: .active, textExpansion: .allowedNotActive)?.contains("Text Expansion") == true)
        #expect(OnboardingView.limitedModeReason(AgentStatus(), inputMonitoring: .notAllowed, textExpansion: .notAllowed) != nil)
        let paused = AgentStatus(pid: 7, running: true, paused: true)
        #expect(OnboardingView.limitedModeReason(paused, inputMonitoring: .active, textExpansion: .active)?.contains("paused") == true)
        let secure = AgentStatus(pid: 7, running: true, secureInputActive: true)
        #expect(OnboardingView.limitedModeReason(secure, inputMonitoring: .active, textExpansion: .active)?.contains("Secure Input") == true)
    }

    @Test func menuStatusReflectsSecureInputAndExistingBlockers() {
        #expect(MenuBarContent.statusLine(AgentStatus(running: true, secureInputActive: true))
                == "Expansion unavailable while Secure Input is on")
        #expect(MenuBarContent.statusLine(AgentStatus(running: true, paused: true, secureInputActive: true))
                == "Expansion paused")
        #expect(MenuBarContent.statusLine(AgentStatus(running: true, crashLoop: true, secureInputActive: true))
                == "Expansion stopped after repeated crashes")
    }

    @Test func permissionRowLabelStatesStateInWords() {
        #expect(PermissionsPanel.rowAccessibilityLabel(title: "Input Monitoring", state: .active, waiting: false) == "Input Monitoring, Active")
        #expect(PermissionsPanel.rowAccessibilityLabel(title: "Text Expansion", state: .notAllowed, waiting: false) == "Text Expansion, Permission required")
        #expect(PermissionsPanel.rowAccessibilityLabel(title: "Text Expansion", state: .notAllowed, waiting: true) == "Text Expansion, Waiting…")
        #expect(PermissionsPanel.rowAccessibilityLabel(title: "Input Monitoring", state: .allowedNotActive, waiting: false) == "Input Monitoring, Allowed, not active yet")
    }
}
