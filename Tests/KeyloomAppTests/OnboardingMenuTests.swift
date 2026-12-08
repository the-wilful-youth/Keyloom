import KeyloomAppModel
import Testing
@testable import KeyloomApp

@Suite
struct OnboardingMenuTests {
    @Test func stepLabelsAndTitles() {
        #expect((0..<3).map(OnboardingView.stepLabel) == ["Step 1 of 3", "Step 2 of 3", "Step 3 of 3"])
        #expect(OnboardingView.titles.count == 3)
        #expect(OnboardingView.advanceTitle(0) == "Continue")
        #expect(OnboardingView.advanceTitle(1) == "Start Agent and Continue")
    }

    @Test func quitFootnoteOnlyWhileAgentRuns() {
        #expect(MenuBarContent.quitFootnote(agentRunning: true) == "Expansion keeps running after quitting")
        #expect(MenuBarContent.quitFootnote(agentRunning: false) == nil)
    }

    @Test func permissionRowLabelStatesStateInWords() {
        #expect(PermissionsPanel.rowAccessibilityLabel(title: "Input Monitoring", state: .active, waiting: false) == "Input Monitoring, Active")
        #expect(PermissionsPanel.rowAccessibilityLabel(title: "Text Expansion", state: .notAllowed, waiting: false) == "Text Expansion, Permission required")
        #expect(PermissionsPanel.rowAccessibilityLabel(title: "Text Expansion", state: .notAllowed, waiting: true) == "Text Expansion, Waiting…")
        #expect(PermissionsPanel.rowAccessibilityLabel(title: "Input Monitoring", state: .allowedNotActive, waiting: false) == "Input Monitoring, Allowed, not active yet")
    }
}
