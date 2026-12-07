import Foundation
import KeyloomCore
import Testing
@testable import KeyloomAppModel

/// The one-screen permission flow: what is verified, which buttons are enabled, when the agent is restarted, and when
/// the bounded check stops. Status always comes from the agent.
@Suite struct PermissionScreenTests {
    let stopped = AgentStatus()
    let imDenied = AgentStatus(inputMonitoringDenied: true)
    let typingDenied = AgentStatus(pid: 7, running: true, postEventDenied: true)
    let allowed = AgentStatus(pid: 7, running: true)

    func version(_ major: Int, _ minor: Int = 0) -> OperatingSystemVersion {
        OperatingSystemVersion(majorVersion: major, minorVersion: minor, patchVersion: 0)
    }

    @Test func verifiedOnlyFromARunningAgent() {
        #expect(!AgentMonitor.isVerified(.inputMonitoring, stopped))
        #expect(!AgentMonitor.isVerified(.textExpansion, stopped))
        #expect(!AgentMonitor.isVerified(.inputMonitoring, imDenied))
        #expect(AgentMonitor.isVerified(.inputMonitoring, typingDenied))
        #expect(!AgentMonitor.isVerified(.textExpansion, typingDenied))
        #expect(AgentMonitor.isVerified(.textExpansion, allowed))
        // A stale "not denied" bit on a stopped agent is not a grant.
        #expect(!AgentMonitor.isVerified(.textExpansion, AgentStatus(pid: 7, running: false)))
    }

    @Test func allowButtonDisabledInFlightAndOnceVerified() {
        #expect(AgentMonitor.allowButtonEnabled(.textExpansion, typingDenied, inFlight: false))
        #expect(!AgentMonitor.allowButtonEnabled(.textExpansion, typingDenied, inFlight: true))
        #expect(!AgentMonitor.allowButtonEnabled(.inputMonitoring, typingDenied, inFlight: false))
        #expect(AgentMonitor.allowButtonEnabled(.inputMonitoring, stopped, inFlight: false))
    }

    @Test func getStartedNeedsBoth() {
        #expect(!AgentMonitor.getStartedEnabled(stopped))
        #expect(!AgentMonitor.getStartedEnabled(imDenied))
        #expect(!AgentMonitor.getStartedEnabled(typingDenied))
        #expect(AgentMonitor.getStartedEnabled(allowed))
    }

    @Test func restartOnceWhenAFreshCheckSeesANewGrant() {
        typealias F = AgentMonitor.FreshPermissions
        func action(_ s: AgentStatus, _ fresh: F?, restarted: Bool = false) -> AgentMonitor.ActivationAction {
            AgentMonitor.activationAction(published: s, fresh: fresh, alreadyRestarted: restarted)
        }
        #expect(action(typingDenied, F(listen: true, post: true)) == .restart)
        #expect(action(typingDenied, F(listen: true, post: true), restarted: true) == .none)
        #expect(action(typingDenied, F(listen: true, post: false)) == .none) // still off
        #expect(action(typingDenied, nil) == .none)                           // check failed
        #expect(action(allowed, F(listen: true, post: true)) == .none)        // agent already has it
        #expect(action(imDenied, F(listen: true, post: false)) == .start)
        #expect(action(imDenied, F(listen: false, post: false)) == .none)
        #expect(action(imDenied, F(listen: true), restarted: true) == .none)
    }

    @Test func diagnoseOutputIsParsed() {
        let text = """
        KeyloomAgent: [listen] Input Monitoring preflight=true
        KeyloomAgent: [listen] listen-only event tap created=true
        KeyloomAgent: [post] PostEvent preflight=false
        KeyloomAgent: [store] /x: 3 enabled snippet(s)
        """
        #expect(AgentMonitor.parseDiagnose(text) == .init(listen: true, post: false))
        #expect(AgentMonitor.parseDiagnose("KeyloomAgent: [post] PostEvent preflight=true\n") == .init(listen: nil, post: true))
        #expect(AgentMonitor.parseDiagnose("") == .init())
        #expect(AgentMonitor.parseDiagnose("Input Monitoring preflight=maybe") == .init())
    }

    @Test func freshCheckOnlyWhilePendingAndUnverified() {
        #expect(AgentMonitor.needsFreshCheck(pending: [.textExpansion], typingDenied))
        #expect(!AgentMonitor.needsFreshCheck(pending: [], typingDenied))           // never without a pending row
        #expect(!AgentMonitor.needsFreshCheck(pending: [.inputMonitoring], typingDenied)) // already verified
        #expect(AgentMonitor.needsFreshCheck(pending: [.inputMonitoring], imDenied))
    }

    @Test func boundedCheckStops() {
        let pending: Set<PermissionKind> = [.textExpansion]
        #expect(AgentMonitor.continueChecking(elapsed: .zero, pending: pending, typingDenied))
        #expect(AgentMonitor.continueChecking(elapsed: .seconds(55), pending: pending, typingDenied))
        #expect(!AgentMonitor.continueChecking(elapsed: .seconds(60), pending: pending, typingDenied)) // time limit
        #expect(!AgentMonitor.continueChecking(elapsed: .seconds(5), pending: pending, allowed))       // success
        #expect(!AgentMonitor.continueChecking(elapsed: .zero, pending: [], typingDenied))             // nothing pending
        #expect(AgentMonitor.permissionCheckInterval == .seconds(5) && AgentMonitor.permissionCheckLimit == .seconds(60))
        #expect(AgentMonitor.permissionChangeDebounce == .milliseconds(500))
    }

    @Test func settingsLinks() {
        #expect(SystemSettingsLink.typing.absoluteString == "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility")
        #expect(SystemSettingsLink.inputMonitoring.absoluteString.hasSuffix("?Privacy_ListenEvent"))
        #expect(SystemSettingsLink.pane(for: .inputMonitoring) == SystemSettingsLink.inputMonitoring)
        #expect(SystemSettingsLink.pane(for: .textExpansion) == SystemSettingsLink.typing)
    }

    @Test func outcomeTextIsShortAndNonTechnical() {
        let blockers: [AgentMonitor.PostAccessOutcome] = [.inputMonitoringNeeded, .needsLoginItemApproval, .timedOut, .couldNotStart("launchctl status 5")]
        #expect(PermissionRequestOutcome.granted.message == nil)
        #expect(PermissionRequestOutcome.openedSettings.message == nil)
        for b in blockers {
            let text = PermissionRequestOutcome.blocked(b).message ?? ""
            #expect(!text.isEmpty && text.count < 80)
            for term in ["TCC", "PostEvent", "CGEvent", "launchd", "launchctl", "XPC"] { #expect(!text.contains(term)) }
        }
    }

    @Test func visibleHelpAndNotesAvoidTechnicalTerms() {
        let texts = [AgentMonitor.permissionHelp(agentPath: "/x/KeyloomAgent.app", version(15)),
                     AgentMonitor.limitedModeNote(postEventGranted: false) ?? "", AgentMonitor.limitedModeNote(postEventGranted: nil) ?? ""]
        for text in texts { for term in ["TCC", "PostEvent", "CGEvent", "launchd"] { #expect(!text.contains(term)) } }
    }
}
