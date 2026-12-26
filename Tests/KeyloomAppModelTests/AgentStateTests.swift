import Foundation
import KeyloomCore
import Testing
@testable import KeyloomAppModel
@testable import KeyloomService

/// WS8: a start is reported by what it produced (AgentState), never by kickstart's status alone. Fake launchctl only.
@Suite struct AgentStateTests {
    /// A fake launchctl: kickstart answers `kick`; each print returns the next job state (the last one repeats).
    final class FakeLaunchctl: @unchecked Sendable {
        var prints: [String]
        var kick: (status: Int32, output: String)
        var calls: [[String]] = []
        init(_ prints: [String], kick: (status: Int32, output: String) = (0, "")) { self.prints = prints; self.kick = kick }
        func callAsFunction(_ args: [String]) -> (status: Int32, output: String) {
            calls.append(args)
            if args.first == "kickstart" { return kick }
            return (0, prints.count > 1 ? prints.removeFirst() : prints[0])
        }
        var kickstarts: [[String]] { calls.filter { $0.first == "kickstart" } }
    }

    static func job(_ state: String, runs: Int, pid: Int? = nil, exit: String? = nil, reason: String? = nil,
                    signal: String? = nil) -> String {
        var lines = ["gui/501/x = {", "\tstate = \(state)", "\truns = \(runs)"]
        if let pid { lines.append("\tpid = \(pid)") }
        if let exit { lines.append("\tlast exit code = \(exit)") }
        if let reason { lines.append("\tlast exit reason = \(reason)") }
        if let signal { lines.append("\tlast terminating signal = \(signal)") }
        lines.append("}")
        return lines.joined(separator: "\n")
    }
    static let idle = job("not running", runs: 0, exit: "(never exited)")

    func start(_ fake: FakeLaunchctl, restart: Bool = false, window: Duration = .seconds(3)) -> AgentState {
        AgentService.verifiedStart("gui/501/x", restart: restart, launchctl: { fake($0) }, window: window)
    }

    @Test func startIsRunningOnlyAfterTheSpawnSettles() {
        let fake = FakeLaunchctl([Self.idle, Self.idle, Self.job("spawn scheduled", runs: 1), Self.job("running", runs: 1, pid: 42)])
        let began = ContinuousClock.now
        #expect(start(fake) == .running(pid: 42))
        #expect(ContinuousClock.now - began >= .seconds(1)) // ran ≥ 1 s, not merely kickstarted
        #expect(fake.kickstarts == [["kickstart", "gui/501/x"]])
    }

    @Test func alreadyRunningIsReportedWithoutAKickstart() {
        let fake = FakeLaunchctl([Self.job("running", runs: 3, pid: 7)])
        #expect(start(fake) == .running(pid: 7) && fake.kickstarts.isEmpty)
    }

    @Test func killedAtSpawnIsTerminatedNotSuccess() { // P3-1: kickstart succeeded, AMFI killed it
        let fake = FakeLaunchctl([Self.idle, Self.idle,
                                  Self.job("not running", runs: 1, reason: "OS_REASON_CODESIGNING | Launch Constraint Violation")])
        guard case .terminated(let d) = start(fake) else { Issue.record("expected terminated"); return }
        #expect(d.contains("OS_REASON_CODESIGNING"))
    }

    @Test func crashRightAfterStartIsTerminated() {
        let fake = FakeLaunchctl([Self.idle, Self.idle, Self.job("not running", runs: 1, signal: "Segmentation fault: 11")])
        #expect(start(fake) == .terminated("crashed (Segmentation fault: 11)"))
    }

    @Test func exit77IsPermissionDenied() {
        let fake = FakeLaunchctl([Self.idle, Self.idle, Self.job("not running", runs: 1, exit: "77: EX_NOPERM")])
        #expect(start(fake) == .permissionDenied)
    }

    @Test func otherExitsAreStartupFailures() {
        let one = FakeLaunchctl([Self.idle, Self.idle, Self.job("not running", runs: 1, exit: "1")])
        #expect(start(one) == .startupFailed("exited with code 1"))
        let zero = FakeLaunchctl([Self.idle, Self.idle, Self.job("not running", runs: 1, exit: "0")])
        #expect(!start(zero).isRunning)
    }

    @Test func launchctlTimeoutIsStartupFailed() {
        let fake = FakeLaunchctl([Self.idle], kick: (AgentService.launchctlTimedOut, "launchctl kickstart timed out after 5 s"))
        guard case .startupFailed = start(fake) else { Issue.record("expected startupFailed"); return }
    }

    @Test func refusedKickstartIsStartupFailedWithItsOutput() {
        let fake = FakeLaunchctl([Self.idle], kick: (113, "Could not find service"))
        #expect(start(fake, window: .milliseconds(300)) == .startupFailed("launchctl kickstart failed (113): Could not find service"))
    }

    @Test func staleExitOfAnOlderSpawnIsNotJudged() { // no new spawn: an old exit 77 says nothing about this start
        let old = Self.job("not running", runs: 2, exit: "77: EX_NOPERM")
        guard case .startupFailed = start(FakeLaunchctl([old]), window: .milliseconds(300)) else { Issue.record("expected startupFailed"); return }
    }

    @Test func unsettledSpawnIsStarting() {
        let fake = FakeLaunchctl([Self.idle, Self.idle, Self.job("xpcproxy", runs: 1)])
        #expect(start(fake, window: .milliseconds(300)) == .starting)
    }

    @Test func restartKillsFirstAndIsVerifiedToo() {
        let fake = FakeLaunchctl([Self.job("running", runs: 1, pid: 5), Self.job("not running", runs: 2, exit: "77: EX_NOPERM")])
        #expect(start(fake, restart: true) == .permissionDenied)
        #expect(fake.kickstarts == [["kickstart", "-k", "gui/501/x"]])
    }

    // MARK: passive state (`keyloom agent status`)

    @Test func passiveStateFromLaunchd() {
        func state(_ out: String, status: Int32 = 0, crashLoop: Bool = false, stale: Bool = false) -> AgentState {
            AgentService.state(print: (status, out), crashLoop: crashLoop, recordStale: stale)
        }
        #expect(state(Self.job("running", runs: 1, pid: 9)) == .running(pid: 9))
        #expect(state(Self.job("running", runs: 1, pid: 9), stale: true) == .running(pid: 9)) // an old agent still runs
        #expect(state(Self.idle) == .stopped)
        #expect(state("Could not find service", status: 113) == .stopped)
        #expect(state(Self.job("spawning", runs: 1)) == .starting)
        #expect(state(Self.job("not running", runs: 1, exit: "77: EX_NOPERM")) == .permissionDenied)
        #expect(state(Self.job("not running", runs: 4, exit: "0"), crashLoop: true) == .terminated("stopped itself after repeated crashes"))
        guard case .reconciliationRequired = state(Self.idle, stale: true) else { Issue.record("expected reconciliationRequired"); return }
        guard case .startupFailed = state("timed out", status: AgentService.launchctlTimedOut) else { Issue.record("expected failure"); return }
    }

    @Test func spawnStateParsesPidExitCodeAndSignal() {
        let s = AgentService.spawnState(Self.job("not running", runs: 2, pid: 12, exit: "77: EX_NOPERM", signal: "Killed: 9"))
        #expect(s.pid == 12 && s.exitCode == 77 && s.signal == "Killed: 9" && s.exited && !s.inProgress)
        #expect(AgentService.spawnState(Self.idle).exitCode == nil)
    }

    // MARK: published status (app, `keyloom status`)

    @Test func publishedStatusMapsOntoTheSameModel() {
        #expect(AgentState.published(running: true, pid: 3, inputMonitoringDenied: false, crashLoop: false) == .running(pid: 3))
        #expect(AgentState.published(running: false, pid: 0, inputMonitoringDenied: true, crashLoop: false) == .permissionDenied)
        #expect(!AgentState.published(running: false, pid: 0, inputMonitoringDenied: false, crashLoop: true).isRunning)
        #expect(AgentState.published(running: false, pid: 0, inputMonitoringDenied: false, crashLoop: false) == .stopped)
    }

    @Test func appStateKeepsARefusedStartUntilTheAgentRuns() {
        let failed = AgentState.terminated("macOS stopped it at launch (OS_REASON_CODESIGNING)")
        #expect(AgentMonitor.agentState(for: AgentStatus(), lastStart: failed) == failed)
        #expect(AgentMonitor.agentState(for: AgentStatus(), lastStart: .running(pid: 1)) == .stopped)
        #expect(AgentMonitor.agentState(for: AgentStatus(pid: 4, running: true), lastStart: failed) == .running(pid: 4))
        #expect(AgentMonitor.agentState(for: AgentStatus(inputMonitoringDenied: true), lastStart: failed) == .permissionDenied)
    }

    @Test func startOutcomesReachThePermissionFlow() {
        #expect(AgentMonitor.launchOutcome(.running(pid: 1)) == nil)
        #expect(AgentMonitor.launchOutcome(.starting) == nil) // keeps waiting for the published status
        #expect(AgentMonitor.launchOutcome(.permissionDenied) == .inputMonitoringNeeded)
        #expect(AgentMonitor.launchOutcome(.terminated("x")) == .couldNotStart("x"))
        #expect(AgentMonitor.launchOutcome(.startupFailed("y")) == .couldNotStart("y"))
    }

    /// UX PM1: messages name only buttons that exist ("Allow Access", "Check Again").
    @Test func permissionMessagesNameRealButtons() {
        let all: [AgentMonitor.PostAccessOutcome] = [.granted, .notGranted, .inputMonitoringNeeded, .needsLoginItemApproval,
                                                     .couldNotStart("x"), .timedOut, .noReply]
        for o in all { #expect(!o.message.contains("Ask macOS")) }
        #expect(AgentMonitor.PostAccessOutcome.timedOut.message.contains("Allow Access"))
    }

    /// Regression (beta.2 runtime): a launchctl timeout during the start watch must still report exit 77 as
    /// "permission needed", read from one more bounded print, not a generic timeout.
    @Test func timedOutStartReportsTheExitItCanStillSee() {
        final class TimeoutThenState: @unchecked Sendable {
            var calls = 0
            func callAsFunction(_ args: [String]) -> (status: Int32, output: String) {
                calls += 1
                if args.first == "kickstart" { return (AgentService.launchctlTimedOut, "launchctl kickstart timed out after 5 s") }
                if calls <= 1 { return (0, AgentStateTests.idle) }
                return (0, AgentStateTests.job("not running", runs: 1, exit: "77: EX_NOPERM"))
            }
        }
        let fake = TimeoutThenState()
        let state = AgentService.verifiedStart("gui/501/x", restart: false, launchctl: { fake($0) }, window: .milliseconds(200))
        #expect(state == .permissionDenied)
    }
}
