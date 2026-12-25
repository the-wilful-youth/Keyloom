import Foundation
import Testing
@testable import KeyloomAppModel
@testable import KeyloomService

/// B5-2: user starts and start-at-login changes made while a registration change is in flight act after it, and the
/// reconcile never stops an agent the user asked to start. Fake launchd calls only.
@MainActor @Suite struct RegistrationOrderingTests {
    final class Log: @unchecked Sendable {
        private let lock = NSLock()
        private var items: [String] = []
        func add(_ s: String) { lock.withLock { items.append(s) } }
        var all: [String] { lock.withLock { items } }
    }

    func monitor(_ log: Log) -> AgentMonitor {
        let m = AgentMonitor(observe: false, isTestIsolated: { false })
        m.serviceStart = { log.add("start"); return .running(pid: 1) }
        m.serviceStop = { log.add("stop") }
        m.serviceRestart = { log.add("restart") }
        m.serviceSetStartAtLogin = { log.add("login \($0)") }
        return m
    }

    /// Lets queued main-actor tasks and serviceQueue work run (bounded).
    func settle(rounds: Int = 200, until done: () -> Bool = { false }) async {
        for _ in 0..<rounds where !done() { try? await Task.sleep(for: .milliseconds(5)) }
    }

    @Test func startDuringReconcileIsNotUndone() async {
        let log = Log()
        let m = monitor(log)
        let (gate, open) = AsyncStream.makeStream(of: Void.self)
        let (entered, enter) = AsyncStream.makeStream(of: Void.self)
        let reconcile = Task {
            await m.reconcileRegistration(wanted: false, reconcile: {
                enter.yield() // called after the reconcile counted itself pending and took its snapshots
                for await _ in gate { break }
                return .reregistered
            })
        }
        for await _ in entered { break } // deterministic: no sleep-based guess that the reconcile has started (SA2-3)
        m.start()
        await settle(rounds: 40)
        #expect(log.all.isEmpty) // the start waits for the reconcile
        open.yield()
        await reconcile.value
        await settle(until: { log.all.contains("start") })
        await settle(rounds: 20) // a wrong stop would land by now
        #expect(log.all == ["start"]) // started after it, and not stopped
    }

    @Test func reconcileStillStopsAnAgentNobodyAskedFor() async {
        let log = Log()
        let m = monitor(log)
        await m.reconcileRegistration(wanted: false, reconcile: { .reregistered })
        await settle(until: { !log.all.isEmpty })
        #expect(log.all == ["stop"])
    }

    @Test func stopDuringReconcileIsNotUndone() async {
        let log = Log()
        let m = monitor(log)
        let (gate, open) = AsyncStream.makeStream(of: Void.self)
        let (entered, enter) = AsyncStream.makeStream(of: Void.self)
        let reconcile = Task {
            await m.reconcileRegistration(wanted: true, reconcile: {
                enter.yield() // called after the reconcile counted itself pending and took its snapshots
                for await _ in gate { break }
                return .reregistered
            })
        }
        for await _ in entered { break } // deterministic: no sleep-based guess that the reconcile has started (SA2-3)
        m.stop() // the user's Stop while the update's reconcile runs (it had the agent running: wanted)
        await settle(until: { log.all == ["stop"] })
        open.yield()
        await reconcile.value
        await settle(rounds: 40) // a wrong start would land by now
        #expect(!log.all.contains("start"))
        #expect(log.all.last == "stop") // the agent the reconcile kickstarted is stopped again
    }

    @Test func stopClickedAfterAWaitingStartOrRestartWins() async {
        let log = Log()
        let m = monitor(log)
        let finish = m.beginRegistrationChangeForTesting()
        m.restart()
        m.start()
        m.stop()
        await settle(until: { log.all == ["stop"] })
        finish()
        await settle(rounds: 40) // a wrong start or restart would land by now
        #expect(log.all == ["stop"])
    }

    @Test func queuedStartAtLoginChangesEndInTheLastChoice() async {
        let log = Log()
        let m = monitor(log)
        let finish = m.beginRegistrationChangeForTesting()
        let clicks = [true, false, true, false, true, false]
        for on in clicks { m.setStartAtLogin(on) }
        await settle(rounds: 40)
        #expect(log.all.isEmpty)
        finish()
        await settle(until: { log.all.count == clicks.count })
        #expect(log.all.count == clicks.count)
        // The changes may run in any order; whichever runs last applies the user's last choice.
        #expect(log.all.last == "login \(clicks.last!)")
    }

    @Test func startAtLoginChangeWaitsForPendingRegistrationChange() async {
        let log = Log()
        let m = monitor(log)
        let finish = m.beginRegistrationChangeForTesting()
        m.setStartAtLogin(false)
        await settle(rounds: 40)
        #expect(log.all.isEmpty)
        finish()
        await settle(until: { !log.all.isEmpty })
        #expect(log.all == ["login false"])
    }
}
