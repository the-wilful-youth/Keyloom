import Foundation
import ServiceManagement
import Testing
@testable import KeyloomAppModel
@testable import KeyloomService

/// AgentService.reconcile against a fake SMAppService: re-registration after an app update (no launchd, temp dirs only).
@Suite struct AgentLifecycleTests {
    final class FakeJob: ServiceJob, @unchecked Sendable {
        var status: SMAppService.Status
        var calls: [String] = []
        var registerError: Error?
        var stopsOnUnregister = true
        init(_ status: SMAppService.Status) { self.status = status }
        func register() throws {
            calls.append("register")
            if let registerError { throw registerError }
            status = .enabled
        }
        func unregisterAndWait() async throws {
            calls.append("unregister")
            if stopsOnUnregister { status = .notRegistered }
        }
    }
    struct Boom: Error {}

    let record = FileManager.default.temporaryDirectory
        .appendingPathComponent("keyloom-lifecycle-\(UUID().uuidString)/registered-com.keyloom.agent.plist")
    func recorded() -> String? { try? String(contentsOf: record, encoding: .utf8) }
    func write(_ id: String) throws {
        try FileManager.default.createDirectory(at: record.deletingLastPathComponent(), withIntermediateDirectories: true)
        try id.write(to: record, atomically: true, encoding: .utf8)
    }
    func run(_ job: FakeJob, _ id: String, timeout: Duration = .seconds(2)) async throws -> AgentService.ReconcileResult {
        try await AgentService.reconcile(job, identity: id, record: record, timeout: timeout)
    }

    @Test func freshInstallIsLeftToInstall() async throws {
        let job = FakeJob(.notFound)
        #expect(try await run(job, "v1") == .notRegistered)
        #expect(job.calls.isEmpty && recorded() == nil)
    }

    @Test func repeatedReconcileWithSameIdentityDoesNothing() async throws {
        try write("v1")
        let job = FakeJob(.enabled)
        for _ in 0..<3 { #expect(try await run(job, "v1") == .upToDate) }
        #expect(job.calls.isEmpty)
    }

    @Test func appUpdateUnregistersThenRegisters() async throws {
        try write("agentA plistA")
        let job = FakeJob(.enabled)
        #expect(try await run(job, "agentB plistA") == .reregistered) // executable changed, plist didn't
        #expect(job.calls == ["unregister", "register"])
        #expect(recorded() == "agentB plistA")
        #expect(try await run(job, "agentB plistA") == .upToDate)
        #expect(job.calls.count == 2)
    }

    @Test func registerFailureKeepsRecordStaleAndRetries() async throws {
        try write("v1")
        let job = FakeJob(.enabled)
        job.registerError = Boom()
        await #expect(throws: AgentServiceError.self) { try await run(job, "v2") }
        #expect(recorded() == "v1")
        job.registerError = nil
        #expect(try await run(job, "v2") == .reregistered) // job is now unregistered: register only
        #expect(job.calls == ["unregister", "register", "register"])
        #expect(recorded() == "v2")
    }

    @Test func interruptedUpgradeRegistersNextRun() async throws {
        try write("v1") // crashed after unregister, before register
        let job = FakeJob(.notRegistered)
        #expect(try await run(job, "v2") == .reregistered)
        #expect(job.calls == ["register"])
    }

    @Test func loginItemTurnedOffByUserIsNotReenabled() async throws {
        try write("v1")
        let job = FakeJob(.requiresApproval)
        #expect(try await run(job, "v2") == .requiresApproval)
        #expect(job.calls.isEmpty && recorded() == "v1")
    }

    @Test func loginStarterDisabledByPreferenceStaysOff() async throws {
        let job = FakeJob(.notRegistered) // setStartAtLogin(false) removes the record
        #expect(try await run(job, "v2") == .notRegistered)
        #expect(job.calls.isEmpty)
    }

    @Test func enabledLoginStarterIsPreservedAcrossUpdate() async throws {
        try write("v1")
        let job = FakeJob(.enabled)
        #expect(try await run(job, "v2") == .reregistered)
        #expect(job.status == .enabled && job.calls == ["unregister", "register"])
    }

    @Test func staleRegistrationWithoutRecordReregistersOnce() async throws {
        let job = FakeJob(.enabled) // registered by a build that predates the record
        #expect(try await run(job, "v1") == .reregistered)
        #expect(try await run(job, "v1") == .upToDate)
        #expect(job.calls == ["unregister", "register"])
    }

    @Test func unreadableRecordIsTreatedAsStale() async throws {
        try FileManager.default.createDirectory(at: record, withIntermediateDirectories: true) // a directory, not a file
        let job = FakeJob(.enabled)
        await #expect(throws: (any Error).self) { try await run(job, "v1") } // can't write the record either
        #expect(job.calls == ["unregister", "register"])
    }

    /// Reconciles with a fake spawn check that answers `rejected` in order.
    func runVerified(_ job: FakeJob, _ id: String, rejected: [Bool], register: Bool = false) async throws -> AgentService.ReconcileResult {
        var answers = rejected
        return try await AgentService.reconcile(job, identity: id, record: record, timeout: .seconds(2), register: register,
                                                spawnCheck: { job.calls.append("spawn"); let r = answers.removeFirst(); return r ? .rejected : .accepted },
                                                throttle: .milliseconds(10))
    }

    @Test func launchConstraintKillIsRepairedOnceThenRecorded() async throws {
        try write("v1")
        let job = FakeJob(.enabled)
        #expect(try await runVerified(job, "v2", rejected: [true, true, false]) == .reregistered)
        #expect(job.calls == ["unregister", "register", "spawn", "spawn", "unregister", "register", "spawn"])
        #expect(recorded() == "v2")
    }

    @Test func persistentLaunchConstraintKillThrowsAndKeepsRecordStale() async throws {
        try write("v1")
        let job = FakeJob(.enabled)
        await #expect(throws: AgentServiceError.self) { try await runVerified(job, "v2", rejected: [true, true, true]) }
        #expect(recorded() == "v1" && job.calls.filter { $0 == "spawn" }.count == 3)
    }

    @Test func manualStartRegistersFreshJobAndRecordsOnlyWhenVerified() async throws {
        let job = FakeJob(.notFound)
        #expect(try await runVerified(job, "v1", rejected: [false], register: true) == .reregistered)
        #expect(job.calls == ["register", "spawn"] && recorded() == "v1")
    }

    @Test func jobThatNeverStopsTimesOutWithoutRegistering() async throws {
        try write("v1")
        let job = FakeJob(.enabled)
        job.stopsOnUnregister = false
        let start = ContinuousClock.now
        await #expect(throws: AgentServiceError.self) { try await run(job, "v2", timeout: .milliseconds(200)) }
        #expect(ContinuousClock.now - start < .seconds(2))
        #expect(job.calls == ["unregister"] && recorded() == "v1")
    }

    // MARK: cross-process lock (RC: app, login starter and CLI reconciling at once)

    @Test func concurrentReconcilesReregisterExactlyOnce() async throws {
        try write("v1")
        let job = FakeJob(.enabled)
        // A slow spawn check holds the lock while the second reconcile waits; it must then see the new record.
        let slow: @Sendable () async -> AgentService.SpawnCheck = { try? await Task.sleep(for: .milliseconds(300)); return .accepted }
        async let a = AgentService.reconcile(job, identity: "v2", record: record, timeout: .seconds(2), spawnCheck: slow)
        async let b = AgentService.reconcile(job, identity: "v2", record: record, timeout: .seconds(2), spawnCheck: slow)
        let results = try await [a, b]
        #expect(results.sorted { "\($0)" < "\($1)" } == [.reregistered, .upToDate])
        #expect(job.calls.filter { $0 == "register" }.count == 1 && recorded() == "v2")
    }

    @Test func lockHeldElsewhereTimesOutWithAClearError() async throws {
        try write("v1")
        let other = open(AgentService.lockURL(record).path, O_RDWR | O_CREAT, 0o600) // "another process"
        defer { close(other) }
        #expect(flock(other, LOCK_EX | LOCK_NB) == 0)
        let job = FakeJob(.enabled)
        do {
            _ = try await AgentService.reconcile(job, identity: "v2", record: record, timeout: .seconds(2), lockTimeout: .milliseconds(300))
            Issue.record("expected a lock timeout")
        } catch let e as AgentServiceError {
            #expect(e.message.contains("Another Keyloom process is updating the background agent"))
        }
        #expect(job.calls.isEmpty && recorded() == "v1")
    }

    @Test func lockIsReleasedAfterAThrow() async throws {
        try write("v1")
        let job = FakeJob(.enabled)
        job.registerError = Boom()
        await #expect(throws: AgentServiceError.self) { try await run(job, "v2") }
        let fd = open(AgentService.lockURL(record).path, O_RDWR)
        defer { close(fd) }
        #expect(fd >= 0 && flock(fd, LOCK_EX | LOCK_NB) == 0)
    }
}

// MARK: bounded launchctl (RC-S4)

@Test func hungToolIsKilledAndReportedAsTimedOut() {
    let start = ContinuousClock.now
    let r = AgentService.run("/bin/sleep", ["30"], timeout: 0.3)
    #expect(r.status == AgentService.launchctlTimedOut && r.output.contains("timed out"))
    #expect(ContinuousClock.now - start < .seconds(3))
    #expect(AgentService.run("/bin/echo", ["hi"], timeout: 5) == (0, "hi\n"))
}

@Test func timedOutLaunchctlIsNeverAcceptedAsAStart() async {
    #expect(await AgentService.spawnCheck("x") { _ in (AgentService.launchctlTimedOut, "") } == .unverified)
    var calls = 0 // print works, kickstart hangs
    let r = await AgentService.spawnCheck("x") { args in
        calls += 1
        return args.first == "kickstart" ? (AgentService.launchctlTimedOut, "") : (0, "x = {\n\truns = 1\n}")
    }
    #expect(r == .unverified && calls == 2)
}

// MARK: login start side effect (RC-S3)

@Test func enablingLoginStartRestoresTheAgentsPriorState() async throws {
    func verify(wasRunning: Bool, runningAfter: Bool = true, keep: Bool = false,
                fails: Bool = false) async -> (stopped: Bool?, stops: Int, threw: Bool) {
        var stops = 0
        do {
            let s = try await AgentService.verifyLoginStart(
                wasRunning: wasRunning, verify: { if fails { throw AgentLifecycleTests.Boom() } },
                isRunning: { runningAfter }, keepRunning: { keep }, stop: { stops += 1; return (0, "") })
            return (s, stops, false)
        } catch { return (nil, stops, true) }
    }
    #expect(await verify(wasRunning: false) == (true, 1, false))                // started only to verify: stopped again
    #expect(await verify(wasRunning: true) == (false, 0, false))                // was running: left running
    #expect(await verify(wasRunning: false, keep: true) == (false, 0, false))   // user started it meanwhile
    #expect(await verify(wasRunning: false, runningAfter: false) == (false, 0, false)) // nothing to stop
    #expect(await verify(wasRunning: false, fails: true) == (nil, 1, true))     // failed verification still restores
}

@Test func onlyInstalledCopiesMayMoveTheRegistration() {
    let home = FileManager.default.homeDirectoryForCurrentUser.path
    #expect(AgentService.isInstalledCopy("/Applications/Keyloom.app"))
    #expect(AgentService.isInstalledCopy(home + "/Applications/Keyloom.app"))
    #expect(!AgentService.isInstalledCopy("/Volumes/Keyloom/Keyloom.app"))
    #expect(!AgentService.isInstalledCopy("/private/var/folders/x/AppTranslocation/ABC/d/Keyloom.app"))
    #expect(!AgentService.isInstalledCopy(home + "/Downloads/Keyloom.app"))
    #expect(!AgentService.isInstalledCopy("/ApplicationsX/Keyloom.app"))
}

@Test func unseenSpawnIsNotRecordedAsVerified() async throws {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    let record = dir.appendingPathComponent("registered-x.plist")
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    try "v1".write(to: record, atomically: true, encoding: .utf8)
    let job = AgentLifecycleTests.FakeJob(.enabled)
    await #expect(throws: AgentServiceError.self) {
        try await AgentService.reconcile(job, identity: "v2", record: record, timeout: .seconds(2),
                                         spawnCheck: { .unverified }, throttle: .milliseconds(10))
    }
    #expect((try? String(contentsOf: record, encoding: .utf8)) == "v1")
}

@Test func spawnStateReadsOnlyTheJobsOwnLines() {
    let out = "gui/501/com.keyloom.agent = {\n\tstate = not running\n\truns = 3\n\tlast exit reason = OS_REASON_CODESIGNING | Launch Constraint Violation\n\tendpoints = {\n\t\t\"com.keyloom.agent.xpc\" = {\n\t\t\tstate = running\n\t\t}\n\t}\n}"
    let s = AgentService.spawnState(out)
    #expect(s.runs == 3 && !s.running && s.killedBySystem)
    let ok = AgentService.spawnState("x = {\n\tstate = running\n\truns = 1\n\tlast exit code = 77: EX_NOPERM\n}")
    #expect(ok.runs == 1 && ok.running && !ok.killedBySystem)
}

// AgentService.run: bounded, race-free output collection (no launchctl; /bin/sh children only).

@Test func runReturnsLargeOutputWithoutPipeDeadlock() {
    let r = AgentService.run("/bin/sh", ["-c", "head -c 200000 /dev/zero | tr '\\0' a"], timeout: 5) // > 64 KiB pipe buffer
    #expect(r.status == 0 && r.output.utf8.count == 200_000)
}

@Test func runTimesOutWhenAGrandchildKeepsThePipeOpen() {
    let start = ContinuousClock.now
    let r = AgentService.run("/bin/sh", ["-c", "sleep 5 & exec sleep 30"], timeout: 1)
    #expect(r.status == AgentService.launchctlTimedOut)
    #expect(ContinuousClock.now - start < .milliseconds(2500))
}

@Test func runReturnsAfterExitEvenIfAGrandchildKeepsThePipeOpen() {
    let start = ContinuousClock.now
    let r = AgentService.run("/bin/sh", ["-c", "sleep 5 & echo hi"], timeout: 5)
    #expect(r.status == 0 && r.output == "hi\n")
    #expect(ContinuousClock.now - start < .milliseconds(2500)) // exit + at most 1 s waiting for EOF
}

@MainActor @Test func agentServiceCallsRunOffTheMainThread() async {
    let ranOnMain = await AgentMonitor.offMain { Thread.isMainThread }
    #expect(!ranOnMain)
}

/// R1: launchd's in-between states after a kickstart must not be read as "exited normally".
@Test func spawnInProgressIsNotAcceptedBeforeAMFIDecides() async {
    func job(_ state: String, runs: Int, reason: String = "") -> String {
        "gui/501/x = {\n\tstate = \(state)\n\truns = \(runs)\n\(reason.isEmpty ? "" : "\tlast exit reason = \(reason)\n")}"
    }
    var prints = [job("not running", runs: 0), job("spawn scheduled", runs: 1), job("xpcproxy", runs: 1),
                  job("not running", runs: 1, reason: "OS_REASON_CODESIGNING | Launch Constraint Violation")]
    let fake: ([String]) -> (status: Int32, output: String) = { args in
        if args.first == "kickstart" { return (0, "") }
        return (0, prints.count > 1 ? prints.removeFirst() : prints[0])
    }
    #expect(await AgentService.spawnCheck("x", launchctl: fake) == .rejected)
    let st = AgentService.spawnState(job("spawning", runs: 2))
    #expect(st.runs == 2 && !st.running && !st.exited && !st.killedBySystem)
}
