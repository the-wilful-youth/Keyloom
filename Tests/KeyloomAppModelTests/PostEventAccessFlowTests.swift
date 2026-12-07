import Foundation
import KeyloomCore
import Testing
@testable import KeyloomAppModel

/// "Ask macOS for Access": start the agent only when needed, request only once it runs, never silently fail.
@MainActor @Suite struct PostEventAccessFlowTests {
    typealias Outcome = AgentMonitor.PostAccessOutcome

    /// Runs the decision with fakes and records the calls made.
    func run(isRunning: Bool, start: Outcome?, granted: Bool?) async -> (Outcome, [String]) {
        var calls: [String] = []
        let outcome = await AgentMonitor.requestPostEventAccess(
            isRunning: isRunning,
            start: { calls.append("start"); return start },
            request: { calls.append("request"); return granted })
        return (outcome, calls)
    }

    @Test func runningAgentIsAskedDirectly() async {
        let (outcome, calls) = await run(isRunning: true, start: .timedOut, granted: true)
        #expect(outcome == .granted)
        #expect(calls == ["request"])
    }

    @Test func stoppedAgentIsStartedThenAsked() async {
        let (outcome, calls) = await run(isRunning: false, start: nil, granted: false)
        #expect(outcome == .notGranted)
        #expect(calls == ["start", "request"])
    }

    @Test(arguments: [Outcome.inputMonitoringNeeded, .needsLoginItemApproval, .timedOut, .couldNotStart("boom")])
    func failedStartGivesItsReasonAndNoRequest(_ failure: Outcome) async {
        let (outcome, calls) = await run(isRunning: false, start: failure, granted: true)
        #expect(outcome == failure)
        #expect(calls == ["start"])
        #expect(!outcome.message.isEmpty)
    }

    @Test func unansweredRequestIsReported() async {
        let (outcome, _) = await run(isRunning: true, start: nil, granted: nil)
        #expect(outcome == .noReply)
    }

    @Test func messagesNameTheNextAction() {
        #expect(Outcome.inputMonitoringNeeded.message.contains("Input Monitoring"))
        #expect(Outcome.needsLoginItemApproval.message.contains("Login Items"))
        #expect(Outcome.timedOut.message.contains("try again"))
        #expect(Outcome.notGranted.message.contains("Accessibility"))
    }

    @Test func doneIsLimitedModeUnlessTypingIsAllowed() {
        #expect(AgentMonitor.limitedModeNote(postEventGranted: true) == nil)
        #expect(AgentMonitor.limitedModeNote(postEventGranted: false)?.contains("snippets aren't inserted") == true)
        #expect(AgentMonitor.limitedModeNote(postEventGranted: nil) != nil)
    }

    @Test func notRunningAgentHasUnknownTypingPermission() {
        #expect(AgentMonitor(observe: false).postEventGranted == nil)
    }

    @Test func typingPaneFollowsTheMacOSVersion() {
        func pane(_ major: Int, _ minor: Int) -> String {
            AgentMonitor.typingPermissionPane(OperatingSystemVersion(majorVersion: major, minorVersion: minor, patchVersion: 1))
        }
        #expect(pane(26, 4) == "System Settings → Privacy & Security → Accessibility")
        #expect(pane(14, 0).hasSuffix("→ Accessibility"))
        #expect(pane(27, 0).hasSuffix("→ Device Control and Data Access (or Accessibility)"))
        #expect(pane(27, 2).hasSuffix("→ Device Control and Data Access (or Accessibility)"))
        #expect(pane(27, 3).hasSuffix("→ System & App Protection Override (or Accessibility)"))
        #expect(pane(28, 0).hasSuffix("→ System & App Protection Override (or Accessibility)"))
    }

    @Test func timedOutRequestNeverSaysStartTheAgent() async {
        // The running agent's reply can be held by a system prompt past the timeout.
        let (outcome, calls) = await run(isRunning: true, start: .timedOut, granted: nil)
        #expect(outcome == .noReply)
        #expect(calls == ["request"])
        #expect(!outcome.message.localizedCaseInsensitiveContains("start the"))
        #expect(outcome.message.contains("Check Again"))
        #expect(AgentClient.postEventRequestTimeout >= 30)
    }

    @Test func liveAgentDetailsOverrideStalePublishedTypingState() {
        func details(post: Bool) -> AgentMonitor.Details {
            .init(snippetCount: 0, generation: 0, listen: true, post: post, paused: false, agentVersion: "x")
        }
        let stale = AgentStatus(pid: 42, running: true, postEventDenied: true)
        #expect(AgentMonitor.applying(details(post: true), to: stale).postEventDenied == false)
        #expect(AgentMonitor.applying(details(post: false), to: AgentStatus(pid: 42, running: true)).postEventDenied == true)
        let stopped = AgentStatus(postEventDenied: true)
        #expect(AgentMonitor.applying(details(post: true), to: stopped) == stopped)
    }

    @Test func helpGivesThePlusRouteAndNeverPromisesAPrompt() {
        let path = "/Applications/Keyloom.app/Contents/Library/LoginItems/KeyloomAgent.app"
        func help(_ major: Int, _ minor: Int) -> String {
            AgentMonitor.permissionHelp(agentPath: path, OperatingSystemVersion(majorVersion: major, minorVersion: minor, patchVersion: 0))
        }
        let new = help(27, 3)
        #expect(new.contains("System & App Protection Override (or Accessibility)") && new.contains("click + below the list"))
        #expect(new.contains("Command-Shift-G") && new.contains(path) && new.contains("Check Again") && new.contains("Drag KeyloomAgent"))
        // 27.3 neither prompts nor lists the agent: promise neither.
        #expect(!new.localizedCaseInsensitiveContains("prompt") && !new.contains("Recently Requested"))
        let old = help(15, 0)
        #expect(old.contains("→ Accessibility") && old.contains("click +"))
        let mid = help(27, 2)
        #expect(mid.contains("Device Control and Data Access (or Accessibility)"))
        for text in [new, old, mid] { #expect(text.contains("Input Monitoring")) }
    }

    @Test func checkAgainRestartsOnlyARunningAgentThatCantType() {
        #expect(AgentMonitor.checkAgainRestarts(AgentStatus(pid: 1, running: true, postEventDenied: true)))
        #expect(!AgentMonitor.checkAgainRestarts(AgentStatus(pid: 1, running: true)))
        #expect(!AgentMonitor.checkAgainRestarts(AgentStatus(postEventDenied: true)))
    }
}
