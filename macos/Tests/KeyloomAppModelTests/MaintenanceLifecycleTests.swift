import Foundation
import Testing
@testable import KeyloomAppModel
import KeyloomCore
@testable import KeyloomStorage
import KeyloomSync

// Database maintenance lifecycle: Delete All ordering, proof of agent exit, sync reconciliation after restore, and
// registration waiters. Temp folders and fakes only: launchd, the real agent lock and the Keychain are never touched.

/// A support folder named "Keyloom" (LocalData.erase insists) with one snippet.
private func supportFolder() throws -> (dir: URL, db: URL) {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent("keyloom-maint-\(UUID().uuidString)/Keyloom")
    let db = dir.appendingPathComponent("keyloom.sqlite3")
    try SnippetStore(url: db).insert(Snippet(name: "A", shortcut: ";a", content: "a"))
    return (dir, db)
}

/// D-3: a backup may not be saved in its source database's folder, so fixtures keep backups in a sibling `backups/`.
private func backupURL(_ dir: URL, _ name: String = "backup.sqlite3") throws -> URL {
    let folder = dir.deletingLastPathComponent().appendingPathComponent("backups")
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    return folder.appendingPathComponent(name)
}

/// An agent that holds a real single-instance lock file (outside the real data folder) until it exits `exitDelay`
/// after `stop()`; nil = it never exits. Records each call in order.
private final class FakeAgentProcess: @unchecked Sendable {
    let lockURL = FileManager.default.temporaryDirectory.appendingPathComponent("keyloom-agentlock-\(UUID().uuidString)/agent.lock")
    private let lock = NSLock()
    private var held: DatabaseMaintenanceLock?
    private var calls: [String] = []
    private var notified = 0
    let exitDelay: TimeInterval?
    var canManageLoginItems = true

    init(exitDelay: TimeInterval?) {
        self.exitDelay = exitDelay
        held = DatabaseMaintenanceLock.tryHoldAgentLock(at: lockURL)
    }

    var log: [String] { lock.withLock { calls } }
    var notifications: Int { lock.withLock { notified } }
    private func record(_ call: String) { lock.withLock { calls.append(call) } }

    var control: DataOperationControl {
        DataOperationControl(
            holdAgentLock: { [self] in record("holdAgentLock"); return DatabaseMaintenanceLock.tryHoldAgentLock(at: lockURL) },
            stop: { [self] in
                record("stop")
                guard let exitDelay else { return }
                DispatchQueue.global().asyncAfter(deadline: .now() + exitDelay) { self.lock.withLock { self.held = nil } }
            },
            canManageLoginItems: { [self] in canManageLoginItems },
            uninstallLoginItems: { [self] in
                // A restart attempted now (KeepAlive, a login item) can't take the lock while maintenance holds it.
                record(DatabaseMaintenanceLock.tryHoldAgentLock(at: lockURL) == nil ? "uninstall(restart blocked)" : "uninstall(restart possible)")
            },
            notifyChange: { [self] in lock.withLock { notified += 1 } })
    }
}

private final class Seen: @unchecked Sendable {
    private let lock = NSLock()
    private var list: [String] = []
    var values: [String] { lock.withLock { list } }
    func add(_ value: String) { lock.withLock { list.append(value) } }
}

/// Counts runs; never touches a sync folder.
private final class CountingRunner: SyncRunner, @unchecked Sendable {
    private let lock = NSLock()
    private var count = 0
    var runs: Int { lock.withLock { count } }
    func runOnce() throws -> SyncSummary { lock.withLock { count += 1 }; return SyncSummary() }
    func rotateKey() throws -> String { "code" }
    func removeDevice(_ deviceID: String) throws -> String { "code" }
}

@MainActor
private func app(_ agent: FakeAgentProcess, db: URL, keys: SyncKeyStore = InMemoryKeyStore(SyncKeyring.generate()),
                 runner: CountingRunner = CountingRunner()) throws -> AppModel {
    let defaults = try #require(UserDefaults(suiteName: "keyloom-test-\(UUID().uuidString)"))
    let sync = SyncCoordinator(storeURL: db, keys: keys, makeRunner: { _, _, _ in runner }, makeWatcher: { _ in nil }, notifies: false)
    let model = AppModel(settings: AppSettings(defaults: defaults), agent: AgentMonitor(observe: false, isTestIsolated: { false }),
                         observeForms: false, sync: sync, control: agent.control, isTestIsolated: { false })
    model.agentStopTimeout = .seconds(3)
    return model
}

/// Sync on, pointing at an existing folder, as the app would have it before maintenance.
@MainActor
private func enableSync(_ model: AppModel, db: URL) throws {
    try SyncSettings(folder: db.deletingLastPathComponent().deletingLastPathComponent().path, enabled: true).save(storeURL: db)
    model.sync.refresh()
}

// MARK: Delete All ordering

@MainActor @Test func failedShutdownChangesNoLoginItemsKeyOrData() async throws {
    let (dir, db) = try supportFolder()
    defer { try? FileManager.default.removeItem(at: dir.deletingLastPathComponent()) }
    let agent = FakeAgentProcess(exitDelay: nil)
    let keys = InMemoryKeyStore(SyncKeyring.generate())
    let model = try app(agent, db: db, keys: keys)
    try enableSync(model, db: db)
    model.agentStopTimeout = .milliseconds(300)
    let problems = await model.deleteAllLocalData(removeSyncKey: true, removeLoginItems: true, directory: dir)
    #expect(problems == [AppModel.agentNotStoppedMessage])
    #expect(!agent.log.contains { $0.hasPrefix("uninstall") })  // login items untouched
    #expect(try keys.load() != nil)                             // credentials untouched
    #expect(try SnippetStore(url: db).all().map(\.shortcut) == [";a"])
    #expect(model.sync.isEnabled && agent.notifications == 0 && model.dataOperation == nil)
}

@MainActor @Test func delayedAgentExitIsAwaitedAndLoginItemsChangeOnlyAfterProof() async throws {
    let (dir, db) = try supportFolder()
    defer { try? FileManager.default.removeItem(at: dir.deletingLastPathComponent()) }
    let agent = FakeAgentProcess(exitDelay: 1.0) // well past the 100 ms poll, so a loaded parallel run still sees it alive
    let model = try app(agent, db: db)
    let problems = await model.deleteAllLocalData(removeSyncKey: false, removeLoginItems: true, directory: dir)
    #expect(problems.isEmpty, "\(problems)")
    let log = agent.log
    let stop = try #require(log.firstIndex(of: "stop"))
    let uninstall = try #require(log.firstIndex { $0.hasPrefix("uninstall") })
    #expect(stop < uninstall)
    #expect(log[uninstall] == "uninstall(restart blocked)")
    #expect(log[..<uninstall].filter { $0 == "holdAgentLock" }.count >= 3) // still alive at the first checks
    #expect(!FileManager.default.fileExists(atPath: dir.path))
    // Released afterwards: a new agent may start.
    #expect(DatabaseMaintenanceLock.tryHoldAgentLock(at: agent.lockURL) != nil)
}

@MainActor @Test func anotherProcessHoldingTheDatabaseBlocksMaintenanceAndRecoveryWorks() async throws {
    let (dir, db) = try supportFolder()
    defer { try? FileManager.default.removeItem(at: dir.deletingLastPathComponent()) }
    let backup = dir.deletingLastPathComponent().appendingPathComponent("backup.sqlite3")
    try SnippetStore(url: db, mode: .readOnly).backup(to: backup)
    let agent = FakeAgentProcess(exitDelay: 0)
    let runner = CountingRunner()
    let model = try app(agent, db: db, runner: runner)
    try enableSync(model, db: db)
    // A CLI writer elsewhere: its shared flock is on its own descriptor (a separate open file description).
    var writer: DatabaseMaintenanceLock? = try DatabaseMaintenanceLock.tryAcquire(at: DatabaseMaintenanceLock.lockURL(forDatabase: db), .shared,
                                                                    bypassingProcessRegistry: true)
    #expect(writer != nil)
    let problems = await model.deleteAllLocalData(removeSyncKey: true, removeLoginItems: true, directory: dir)
    #expect(problems.count == 1 && problems[0].hasPrefix(DatabaseMaintenanceLock.busyMessage))
    await #expect(throws: ValidationError.self) { try await model.restoreBackup(from: backup, storeURL: db) }
    #expect(!agent.log.contains("stop") && FileManager.default.fileExists(atPath: db.path))
    // Sync resumed after each aborted operation, on the unchanged configuration.
    await model.sync.waitUntilIdle()
    #expect(model.sync.isEnabled && runner.runs == 2 && model.sync.error == nil)
    withExtendedLifetime(writer) {}
    writer = nil
    #expect(await model.deleteAllLocalData(removeSyncKey: false, removeLoginItems: false, directory: dir).isEmpty)
    #expect(!FileManager.default.fileExists(atPath: dir.path))
}

// MARK: sync after restore

@MainActor @Test func restoreResumesSyncOnlyWithTheRestoredDatabaseIdentity() async throws {
    let (dir, db) = try supportFolder()
    defer { try? FileManager.default.removeItem(at: dir.deletingLastPathComponent()) }
    // A backup of a different library, with different snippets, sync device name and peers.
    let other = dir.deletingLastPathComponent().appendingPathComponent("other.sqlite3")
    let source = try SnippetStore(url: other)
    try source.insert(Snippet(name: "B", shortcut: ";b", content: "b"))
    try source.setSyncDeviceName("Restored Mac")
    source.close()
    let backup = try backupURL(dir)
    try SnippetStore(url: other, mode: .readOnly).backup(to: backup)

    let runner = CountingRunner()
    let seen = Seen()
    let defaults = try #require(UserDefaults(suiteName: "keyloom-test-\(UUID().uuidString)"))
    let sync = SyncCoordinator(storeURL: db, keys: InMemoryKeyStore(SyncKeyring.generate()), makeRunner: { _, url, _ in
        seen.add(try SnippetStore(url: url, mode: .readOnly).syncDeviceID) // the identity each run would use
        return runner
    }, makeWatcher: { _ in nil }, notifies: false)
    let model = AppModel(settings: AppSettings(defaults: defaults), agent: AgentMonitor(observe: false, isTestIsolated: { false }),
                         observeForms: false, sync: sync, control: FakeAgentProcess(exitDelay: 0).control, isTestIsolated: { false })
    try enableSync(model, db: db)
    let before = sync.deviceID
    try await model.restoreBackup(from: backup, storeURL: db)
    await sync.waitUntilIdle()
    #expect(sync.isEnabled && sync.error == nil && runner.runs == 1)
    #expect(sync.deviceName == "Restored Mac")                        // reloaded, not the pre-restore state
    #expect(!sync.deviceID.isEmpty && sync.deviceID != before)          // a restore is a new sync device by design
    #expect(seen.values == [sync.deviceID])                             // the only run used the restored identity
}

@MainActor @Test func settingsChangedDuringMaintenanceKeepSyncPaused() async throws {
    let (dir, db) = try supportFolder()
    defer { try? FileManager.default.removeItem(at: dir.deletingLastPathComponent()) }
    let runner = CountingRunner()
    let model = try app(FakeAgentProcess(exitDelay: 0), db: db, runner: runner)
    try enableSync(model, db: db)
    await model.sync.beginDatabaseMaintenance()
    try SyncSettings(folder: dir.path, enabled: true).save(storeURL: db) // another folder appeared meanwhile
    model.sync.endDatabaseMaintenance()
    await model.sync.waitUntilIdle()
    #expect(runner.runs == 0 && model.sync.error == SyncCoordinator.configurationChangedMessage)
    model.sync.requestSync() // Sync Now: the user resumes with the configuration now on disk
    await model.sync.waitUntilIdle()
    #expect(runner.runs == 1)
}

@MainActor @Test func failedRestoreKeepsTheConfigurationAndResumes() async throws {
    let (dir, db) = try supportFolder()
    defer { try? FileManager.default.removeItem(at: dir.deletingLastPathComponent()) }
    let junk = dir.deletingLastPathComponent().appendingPathComponent("junk.sqlite3")
    try Data("junk".utf8).write(to: junk)
    let runner = CountingRunner()
    let agent = FakeAgentProcess(exitDelay: 0)
    let model = try app(agent, db: db, runner: runner)
    try enableSync(model, db: db)
    let before = model.sync.deviceID
    await #expect(throws: StoreError.self) { try await model.restoreBackup(from: junk, storeURL: db) }
    await model.sync.waitUntilIdle()
    #expect(model.sync.isEnabled && model.sync.deviceID == before && runner.runs == 1)
    #expect(!agent.log.contains("stop")) // rejected before the agent was touched
}

@MainActor @Test func workQueuedBeforeMaintenanceIsDiscarded() async throws {
    let (dir, db) = try supportFolder()
    defer { try? FileManager.default.removeItem(at: dir.deletingLastPathComponent()) }
    let runner = CountingRunner()
    let model = try app(FakeAgentProcess(exitDelay: 0), db: db, runner: runner)
    try enableSync(model, db: db)
    let sync = model.sync
    sync.requestSync()
    sync.requestSync() // pending behind the active run
    await sync.beginDatabaseMaintenance()
    #expect(runner.runs == 1 && !sync.isRunning) // the pending run was dropped, not run
    sync.requestSync()
    #expect(!sync.isRunning)
    sync.endDatabaseMaintenance()
    await sync.waitUntilIdle()
    #expect(runner.runs == 2) // exactly one run: the resume
}

// MARK: registration waiters

@MainActor @Test func everyRegistrationWaiterResumesOnceWithTheRightOutcome() async throws {
    let monitor = AgentMonitor(observe: false, isTestIsolated: { false })
    #expect(await monitor.waitForRegistrationChanges()) // nothing pending

    let finish = monitor.beginRegistrationChangeForTesting()
    let waiters = (0..<3).map { _ in Task { await monitor.waitForRegistrationChanges() } }
    let cancelled = Task { await monitor.waitForRegistrationChanges() }
    for _ in 0..<5 { await Task.yield() }
    cancelled.cancel()
    #expect(await cancelled.value == false)
    finish()
    for waiter in waiters { #expect(await waiter.value) }

    monitor.registrationWaitLimit = .milliseconds(50)
    let stuck = monitor.beginRegistrationChangeForTesting()
    #expect(await monitor.waitForRegistrationChanges() == false) // bounded
    stuck()
    #expect(await monitor.waitForRegistrationChanges())
}

// MARK: cross-process lock

@Test func maintenanceLockExcludesOtherDescriptorsAndReleasesOnClose() throws {
    let url = FileManager.default.temporaryDirectory.appendingPathComponent("keyloom-lock-\(UUID().uuidString)/\(DatabaseMaintenanceLock.fileName)")
    defer { try? FileManager.default.removeItem(at: url.deletingLastPathComponent()) }
    var shared = try DatabaseMaintenanceLock.tryAcquire(at: url, .shared, bypassingProcessRegistry: true)
    #expect(shared != nil)
    #expect(try DatabaseMaintenanceLock.tryAcquire(at: url, .exclusive) == nil) // a writer is active
    shared = nil
    var exclusive = try DatabaseMaintenanceLock.tryAcquire(at: url, .exclusive)
    #expect(exclusive != nil)
    #expect(try DatabaseMaintenanceLock.tryAcquire(at: url, .shared, bypassingProcessRegistry: true) == nil) // another process
    #expect(try DatabaseMaintenanceLock.tryAcquire(at: url, .shared) != nil) // this process's own writes during its maintenance
    exclusive = nil
    #expect(try DatabaseMaintenanceLock.tryAcquire(at: url, .shared, bypassingProcessRegistry: true) != nil)
}

// MARK: connection and lock-file lifetime (source review follow-up)

@Test func readWriteConnectionsHoldTheSharedLockForTheirLifetime() throws {
    let (dir, db) = try supportFolder()
    defer { try? FileManager.default.removeItem(at: dir.deletingLastPathComponent()) }
    let lockURL = DatabaseMaintenanceLock.lockURL(forDatabase: db)
    // An open writer (the agent's counter transaction, an import) keeps maintenance from replacing its file...
    let open = try SnippetStore(url: db)
    #expect(try DatabaseMaintenanceLock.tryAcquire(at: lockURL, .exclusive, bypassingProcessRegistry: true) == nil)
    open.close()
    // ...and once maintenance runs elsewhere, no new writer can open the file until it has finished.
    var other = try DatabaseMaintenanceLock.tryAcquire(at: lockURL, .exclusive, bypassingProcessRegistry: true)
    #expect(other != nil)
    #expect(throws: StoreError.conflict(DatabaseMaintenanceLock.busyMessage)) { try SnippetStore(url: db) }
    #expect(try SnippetStore(url: db, mode: .readOnly).all().count == 1) // reads never write; they aren't blocked
    other = nil
    #expect(try SnippetStore(url: db).all().count == 1)
}

@Test func ownMaintenanceGrantsOwnConnectionsUnderAnySpellingOfTheFolder() throws {
    let (dir, db) = try supportFolder()
    defer { try? FileManager.default.removeItem(at: dir.deletingLastPathComponent()) }
    #expect(dir.path.hasPrefix("/var/")) // the temp folder is reached through the /var → /private/var symlink
    let held = try DatabaseMaintenanceLock.tryAcquire(forFolder: dir, .exclusive)
    #expect(held != nil)
    #expect(try SnippetStore(url: db).all().count == 1) // SnippetStore resolves to /private/var: still this process's grant
    withExtendedLifetime(held) {}
}

@Test func eraseRenamesTheFolderAwayBeforeRemovingIt() throws {
    let (dir, _) = try supportFolder()
    defer { try? FileManager.default.removeItem(at: dir.deletingLastPathComponent()) }
    let held = try DatabaseMaintenanceLock.tryAcquire(forFolder: dir, .exclusive)
    let lockFile = DatabaseMaintenanceLock.lockURL(forFolder: dir)
    var before = stat()
    #expect(stat(lockFile.path, &before) == 0)
    try LocalData.erase(directory: dir)
    #expect(!FileManager.default.fileExists(atPath: dir.path))
    #expect(try FileManager.default.contentsOfDirectory(atPath: dir.deletingLastPathComponent().path).isEmpty) // no leftover
    // The path is free again only now: a new lock there is a different file, so it can't be confused with the held one.
    let fresh = try DatabaseMaintenanceLock.tryAcquire(at: lockFile, .exclusive, bypassingProcessRegistry: true)
    var after = stat()
    #expect(fresh != nil && stat(lockFile.path, &after) == 0 && after.st_ino != before.st_ino)
    withExtendedLifetime(held) {}
}

// MARK: sync key identity

@Test func keyringDigestDistinguishesKeysWithoutRevealingThem() throws {
    let a = SyncKeyring.generate(), b = SyncKeyring.generate()
    #expect(a.comparisonDigest == a.comparisonDigest && a.comparisonDigest != b.comparisonDigest)
    #expect(a.comparisonDigest.count == 32 && !"\(a)".contains(a.comparisonDigest.base64EncodedString()))
}

@MainActor @Test func aReplacedSyncKeyKeepsSyncPaused() async throws {
    let (dir, db) = try supportFolder()
    defer { try? FileManager.default.removeItem(at: dir.deletingLastPathComponent()) }
    let keys = InMemoryKeyStore(SyncKeyring.generate())
    let runner = CountingRunner()
    let model = try app(FakeAgentProcess(exitDelay: 0), db: db, keys: keys, runner: runner)
    try enableSync(model, db: db)
    await model.sync.beginDatabaseMaintenance()
    try keys.save(SyncKeyring.generate()) // a different key, still "a key"
    model.sync.endDatabaseMaintenance()
    await model.sync.waitUntilIdle()
    #expect(runner.runs == 0 && model.sync.error == SyncCoordinator.configurationChangedMessage)
}
