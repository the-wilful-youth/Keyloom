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
    _ = latch.check(.success(nil))
    #expect(!latch.isBound)
    _ = latch.check(.success(URL(fileURLWithPath: "/tmp/keyloom-test.sqlite3")))
    #expect(latch.isBound)
}
