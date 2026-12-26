import Foundation
import Testing
@testable import KeyloomAppModel
import KeyloomCore
@testable import KeyloomStorage
import KeyloomSync

// A test-isolated app process must not change production resources: the Keychain sync key, login items or the agent's
// launchd job. Isolation is simulated through the injected gate; the real marker, launchd and Keychain are never used.

/// Records every launchd / login-item call Delete All makes (all fakes; nothing real is called).
private final class RecordingControl: @unchecked Sendable {
    private let lock = NSLock()
    private var calls: [String] = []
    private var stopped = false
    var log: [String] { lock.withLock { calls } }
    let agentLockURL = FileManager.default.temporaryDirectory.appendingPathComponent("keyloom-agentlock-\(UUID().uuidString)/agent.lock")

    var control: DataOperationControl {
        DataOperationControl(
            holdAgentLock: { [self] in
                let exited = lock.withLock { calls.append("holdAgentLock"); return stopped }
                return exited ? DatabaseMaintenanceLock.tryHoldAgentLock(at: agentLockURL) : nil
            },
            stop: { [self] in lock.withLock { calls.append("stop"); stopped = true } },
            canManageLoginItems: { [self] in lock.withLock { calls.append("canManageLoginItems") }; return false },
            uninstallLoginItems: { [self] in lock.withLock { calls.append("uninstallLoginItems") } },
            notifyChange: {})
    }
}

@MainActor
private func deleteAll(isolated: Bool) async throws -> (problems: [String], calls: [String], keyKept: Bool) {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent("keyloom-iso-\(UUID().uuidString)/Keyloom")
    let db = dir.appendingPathComponent("keyloom.sqlite3")
    try SnippetStore(url: db).close()
    let keys = InMemoryKeyStore(SyncKeyring.generate())
    let recorder = RecordingControl()
    let defaults = try #require(UserDefaults(suiteName: "keyloom-test-\(UUID().uuidString)"))
    let app = AppModel(settings: AppSettings(defaults: defaults, isTestIsolated: { isolated }),
                       agent: AgentMonitor(observe: false, isTestIsolated: { isolated }), observeForms: false,
                       sync: SyncCoordinator(storeURL: db, keys: keys, makeWatcher: { _ in nil }, notifies: false),
                       control: recorder.control, isTestIsolated: { isolated })
    let problems = await app.deleteAllLocalData(removeSyncKey: true, removeLoginItems: true, directory: dir)
    return (problems, recorder.log, try keys.load() != nil)
}

@MainActor @Test func deleteAllUnderIsolationLeavesAgentLoginItemsAndKeyAlone() async throws {
    let r = try await deleteAll(isolated: true)
    #expect(r.calls.isEmpty)          // no launchd stop, no login-item removal
    #expect(r.keyKept)                // the sync key store is not asked to delete
    #expect(r.problems == [AppModel.isolationMessage])
}

@MainActor @Test func deleteAllWithoutIsolationStillStopsTheAgentAndForgetsTheKey() async throws {
    let r = try await deleteAll(isolated: false)
    let stop = try #require(r.calls.firstIndex(of: "stop"))
    let loginItems = try #require(r.calls.firstIndex(of: "canManageLoginItems"))
    #expect(stop < loginItems) // registration changes only after the agent is proven gone
    #expect(!r.keyKept)
    #expect(r.problems.isEmpty)
}

@MainActor @Test func agentLifecycleIsRefusedUnderIsolation() async {
    // Each call returns before any AgentService (launchctl / SMAppService) work is scheduled.
    let agent = AgentMonitor(observe: false, isTestIsolated: { true })
    let actions: [(AgentMonitor) -> Void] = [{ $0.start() }, { $0.stop() }, { $0.restart() },
                                             { $0.setStartAtLogin(true) }, { $0.setStartAtLogin(false) }]
    for action in actions {
        agent.lastError = nil
        action(agent)
        #expect(agent.lastError == TestIsolationRefusal.message)
    }
    #expect(await agent.startAndWait() == .couldNotStart("test isolation is active"))
}

@MainActor @Test func openAtLoginIsRefusedUnderIsolation() throws {
    let defaults = try #require(UserDefaults(suiteName: "keyloom-test-\(UUID().uuidString)"))
    let settings = AppSettings(defaults: defaults, isTestIsolated: { true })
    #expect(throws: TestIsolationRefusal()) { try settings.setOpenAtLogin(true) }
    #expect(throws: TestIsolationRefusal()) { try settings.setOpenAtLogin(false) }
}

@Test func syncUsesAnInMemoryKeyStoreUnderIsolation() {
    #expect(SyncCoordinator.defaultKeys(isTestIsolated: true) is InMemoryKeyStore)
    #expect(SyncCoordinator.defaultKeys(isTestIsolated: false) is KeychainKeyStore) // constructing it touches nothing
}

@Test func latchReportsBindingWithoutTouchingDisk() {
    let latch = TestIsolation.Latch()
    #expect(!latch.isBound)
    _ = latch.check(.success(URL(fileURLWithPath: "/tmp/keyloom-test.sqlite3")))
    #expect(latch.isBound)
    // Startup-only: a process that first resolved the real database stays there, whatever is resolved later.
    let real = TestIsolation.Latch()
    _ = real.check(.success(nil))
    #expect(!real.isBound)
    #expect(real.check(.success(URL(fileURLWithPath: "/tmp/keyloom-test.sqlite3"))) == .success(nil))
    #expect(!real.isBound)
}

// TE-01: under isolation the app must never open the agent job's Mach service: launchd would start the production agent
// on demand. `openConnection` counts every connection the client would open (none is real: it always returns nil).

@MainActor
private final class ConnectionCounter {
    var opened = 0
    func open(_: NSXPCInterface) -> NSXPCConnection? { opened += 1; return nil }
}

@MainActor
private func runningMonitor(isolated: @escaping () -> Bool) -> (AgentMonitor, ConnectionCounter) {
    let counter = ConnectionCounter()
    let monitor = AgentMonitor(observe: false, isTestIsolated: isolated, openConnection: counter.open)
    monitor.setStatusForTesting(AgentStatus(pid: getpid(), running: true)) // a running (test) agent was published
    return (monitor, counter)
}

@MainActor @Test func isolatedAppNeverOpensTheAgentService() async {
    let (monitor, counter) = runningMonitor(isolated: { true })
    for _ in 0..<3 { await monitor.refreshDetails() } // startup (main window, Settings) and repeated refreshes
    let client = monitor.clientForTesting
    _ = await client.setPaused(true)
    _ = await client.requestPostEventAccess()
    _ = await client.pendingForm()                    // the form check at launch
    _ = await client.submitForm("id", values: Data())
    _ = await client.cancelForm("id")
    #expect(counter.opened == 0)
    #expect(monitor.details == nil)
    #expect(monitor.isRunning) // the published test agent still shows as running
}

@MainActor @Test func nonIsolatedAppStillAsksTheRunningAgent() async {
    let (monitor, counter) = runningMonitor(isolated: { false })
    await monitor.refreshDetails()
    #expect(counter.opened == 1)
    _ = await monitor.clientForTesting.pendingForm() // version handshake first; nil answer stops there
    #expect(counter.opened == 2)
}

@MainActor @Test func stoppedAgentIsNeverContacted() async {
    let counter = ConnectionCounter()
    let monitor = AgentMonitor(observe: false, isTestIsolated: { false }, openConnection: counter.open)
    await monitor.refreshDetails()
    #expect(counter.opened == 0)
}

@MainActor @Test func removingTheMarkerKeepsTheAppIsolated() async throws {
    // The real gate (TestIsolation.isActive's logic) on a throwaway home and a fresh latch: the marker exists at
    // startup, teardown removes it while the app still runs, and the app must still not connect.
    let home = FileManager.default.temporaryDirectory.appendingPathComponent("keyloom-te01-\(UUID().uuidString)")
    let db = home.appendingPathComponent("test/keyloom.sqlite3")
    try FileManager.default.createDirectory(at: db.deletingLastPathComponent(), withIntermediateDirectories: true)
    try SnippetStore(url: db).close()
    let marker = TestIsolation.markerURL(home: home)
    try FileManager.default.createDirectory(at: marker.deletingLastPathComponent(), withIntermediateDirectories: true)
    try (db.path + "\n").write(to: marker, atomically: true, encoding: .utf8)
    defer { try? FileManager.default.removeItem(at: home) }
    let latch = TestIsolation.Latch()
    let isolated = { TestIsolation.isActive(home: home, environment: [:], latch: latch) }
    #expect(isolated()) // app launch: TestIsolation.enforce resolves the marker and binds the latch
    #expect(latch.isBound)

    let (monitor, counter) = runningMonitor(isolated: isolated)
    await monitor.refreshDetails()
    try FileManager.default.removeItem(at: marker) // teardown
    await monitor.refreshDetails()
    _ = await monitor.clientForTesting.pendingForm()
    #expect(counter.opened == 0)
    #expect(isolated())
}
