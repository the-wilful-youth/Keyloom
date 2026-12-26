import Foundation
import Testing
@testable import KeyloomAppModel
import KeyloomCore
import KeyloomStorage
import KeyloomSync

// K-07 (stale connection after restore / repair / Delete All) and K-08 (Delete All froze the main thread).
// Temp folders only; the agent is a fake, so launchd and the real agent are never touched.

/// A support folder named "Keyloom" (LocalData.erase insists) holding a database with `seed`.
private func supportFolder(_ seed: [Snippet] = []) throws -> (dir: URL, db: URL) {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent("keyloom-life-\(UUID().uuidString)/Keyloom")
    let db = dir.appendingPathComponent("keyloom.sqlite3")
    let store = try SnippetStore(url: db)
    for s in seed { try store.insert(s) }
    store.close()
    return (dir, db)
}

/// D-3: a backup may not be saved in its source database's folder, so fixtures keep backups in a sibling `backups/`.
private func backupURL(_ dir: URL, _ name: String = "backup.sqlite3") throws -> URL {
    let folder = dir.deletingLastPathComponent().appendingPathComponent("backups")
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    return folder.appendingPathComponent(name)
}

/// A launchd stand-in: each status call blocks like `launchctl` does; the agent exits `exitAfter` after `stop()`
/// (never, when nil).
private final class FakeAgent: @unchecked Sendable {
    private let lock = NSLock()
    private var stoppedAt: Date?
    private(set) var stops = 0
    private(set) var notifications = 0
    let callDelay: TimeInterval
    let exitAfter: TimeInterval?
    /// A temp stand-in for the agent's single-instance lock (never the real one).
    let agentLockURL = FileManager.default.temporaryDirectory.appendingPathComponent("keyloom-agentlock-\(UUID().uuidString)/agent.lock")

    init(callDelay: TimeInterval = 0.15, exitAfter: TimeInterval? = 0.5) { self.callDelay = callDelay; self.exitAfter = exitAfter }

    var control: DataOperationControl {
        DataOperationControl(
            holdAgentLock: { [self] in
                Thread.sleep(forTimeInterval: callDelay) // a blocking call: must never run on the main thread
                let exited = lock.withLock { stoppedAt.map { at in exitAfter.map { Date().timeIntervalSince(at) >= $0 } ?? false } ?? false }
                return exited ? DatabaseMaintenanceLock.tryHoldAgentLock(at: agentLockURL) : nil
            },
            stop: { [self] in lock.withLock { stops += 1; stoppedAt = stoppedAt ?? Date() } },
            canManageLoginItems: { false }, uninstallLoginItems: {},
            notifyChange: { [self] in lock.withLock { notifications += 1 } })
    }
}

@MainActor
private func model(_ agent: FakeAgent, storeURL: URL) throws -> AppModel {
    let defaults = try #require(UserDefaults(suiteName: "keyloom-test-\(UUID().uuidString)"))
    return AppModel(settings: AppSettings(defaults: defaults), agent: AgentMonitor(observe: false), observeForms: false,
                    sync: SyncCoordinator(storeURL: storeURL, keys: InMemoryKeyStore(), makeWatcher: { _ in nil }, notifies: false),
                    control: agent.control, isTestIsolated: { false })
}

// MARK: K-07: the library reopens a replaced or deleted database

@MainActor @Test func libraryReopensItsStoreAfterARestore() throws {
    let (dir, db) = try supportFolder([Snippet(name: "Old", shortcut: ";old", content: "before")])
    let backupSource = dir.deletingLastPathComponent().appendingPathComponent("other.sqlite3")
    try SnippetStore(url: backupSource).insert(Snippet(name: "New", shortcut: ";new", content: "restored"))
    let backup = try backupURL(dir)
    try SnippetStore(url: backupSource, mode: .readOnly).backup(to: backup)

    let lib = SnippetLibrary(storeURL: db, notifies: false)
    lib.open()
    #expect(lib.snippets.map(\.shortcut) == [";old"])
    _ = try SnippetStore.restore(from: backup, to: db) // as the CLI or another window would, behind the library's back
    lib.reload()
    #expect(lib.snippets.map(\.shortcut) == [";new"] && lib.loadError == nil)   // not the pre-restore library
    try lib.save(Snippet(name: "After", shortcut: ";after", content: "x"), isNew: true) // no "readonly database"
    #expect(try SnippetStore(url: db).all().map(\.shortcut) == [";after", ";new"])
    lib.close()
}

@MainActor @Test func libraryWritesGoToTheNewFileAfterARepairStyleReplacement() throws {
    let (dir, db) = try supportFolder([Snippet(name: "A", shortcut: ";a", content: "a")])
    let lib = SnippetLibrary(storeURL: db, notifies: false)
    lib.open()
    // doctor --repair: a new database renamed over the path, without the library reloading first.
    let fresh = dir.appendingPathComponent("fresh.sqlite3")
    try SnippetStore(url: fresh).insert(Snippet(name: "R", shortcut: ";r", content: "repaired"))
    #expect(rename(fresh.path, db.path) == 0)
    try lib.save(Snippet(name: "B", shortcut: ";b", content: "b"), isNew: true)
    #expect(try SnippetStore(url: db).all().map(\.shortcut) == [";b", ";r"])
    lib.close()
}

@MainActor @Test func libraryStartsEmptyAfterTheDatabaseIsDeleted() throws {
    let (dir, db) = try supportFolder([Snippet(name: "A", shortcut: ";a", content: "a")])
    let lib = SnippetLibrary(storeURL: db, notifies: false)
    lib.open()
    try LocalData.erase(directory: dir)
    lib.reload()
    #expect(lib.snippets.isEmpty && lib.loadError == nil)
    try lib.save(Snippet(name: "B", shortcut: ";b", content: "b"), isNew: true)
    #expect(try SnippetStore(url: db).all().map(\.shortcut) == [";b"])
    lib.close()
}

// MARK: K-08: Delete All is async and coordinated with the agent

@MainActor @Test func deleteAllNeverBlocksTheMainActor() async throws {
    let (dir, db) = try supportFolder([Snippet(name: "A", shortcut: ";a", content: "a")])
    let agent = FakeAgent(callDelay: 0.15, exitAfter: 0.6)
    let app = try model(agent, storeURL: db)
    let operation = Task { await app.deleteAllLocalData(removeSyncKey: true, removeLoginItems: false, directory: dir) }
    // The main actor keeps running while the operation waits for the agent (it used to sleep on it for up to 15 s).
    var ticks = 0, sawProgress = false
    let start = ContinuousClock.now
    while app.dataOperation != nil || ticks == 0 {
        if app.dataOperation == .deletingAllData { sawProgress = true }
        ticks += 1
        try await Task.sleep(for: .milliseconds(10))
        if ContinuousClock.now - start > .seconds(10) { break }
    }
    let problems = await operation.value
    #expect(problems.isEmpty, "\(problems)")
    #expect(sawProgress && ticks >= 20, "main actor ticks while deleting: \(ticks)")
    #expect(agent.stops == 1 && agent.notifications == 1)
    #expect(!FileManager.default.fileExists(atPath: dir.path))
    #expect(app.dataOperation == nil)
}

@MainActor @Test func deleteAllAbortsWithoutDeletingWhenTheAgentWontStop() async throws {
    let (dir, db) = try supportFolder([Snippet(name: "A", shortcut: ";a", content: "a")])
    let agent = FakeAgent(callDelay: 0.01, exitAfter: nil)
    let app = try model(agent, storeURL: db)
    app.agentStopTimeout = .milliseconds(300)
    let problems = await app.deleteAllLocalData(removeSyncKey: true, removeLoginItems: false, directory: dir)
    #expect(problems == [AppModel.agentNotStoppedMessage])
    #expect(try SnippetStore(url: db).all().map(\.shortcut) == [";a"])
    #expect(agent.notifications == 0 && app.dataOperation == nil)
    // Consistent afterwards: a retry once the agent can stop succeeds.
    let retry = try model(FakeAgent(callDelay: 0.01, exitAfter: 0), storeURL: db)
    #expect(await retry.deleteAllLocalData(removeSyncKey: false, removeLoginItems: false, directory: dir).isEmpty)
    #expect(!FileManager.default.fileExists(atPath: dir.path))
}

@MainActor @Test func restoreAndDeleteAllCannotOverlapAndLibrariesWait() async throws {
    let (dir, db) = try supportFolder([Snippet(name: "A", shortcut: ";a", content: "a")])
    let backup = dir.deletingLastPathComponent().appendingPathComponent("b.sqlite3")
    try SnippetStore(url: db, mode: .readOnly).backup(to: backup)
    let agent = FakeAgent(callDelay: 0.05, exitAfter: 0.5)
    let app = try model(agent, storeURL: db)
    let lib = SnippetLibrary(storeURL: db, notifies: false)
    lib.open()
    let deletion = Task { await app.deleteAllLocalData(removeSyncKey: false, removeLoginItems: false, directory: dir) }
    while app.dataOperation == nil { await Task.yield() }
    await #expect(throws: (any Error).self) { try await app.restoreBackup(from: backup, storeURL: db) }
    #expect(await app.deleteAllLocalData(removeSyncKey: false, removeLoginItems: false, directory: dir) == [AppModel.busyMessage])
    #expect(throws: (any Error).self) { try lib.save(Snippet(name: "B", shortcut: ";b", content: "b"), isNew: true) } // no reopen mid-deletion
    lib.reload()
    #expect(lib.snippets.map(\.shortcut) == [";a"]) // keeps showing what it had
    #expect(await deletion.value.isEmpty)
    #expect(!FileManager.default.fileExists(atPath: dir.path))
    lib.reload()
    #expect(lib.snippets.isEmpty && lib.loadError == nil)
    lib.close()
}

@MainActor @Test func asyncRestoreReplacesTheLibraryAndNotifies() async throws {
    let (dir, db) = try supportFolder([Snippet(name: "A", shortcut: ";a", content: "a")])
    let backup = try backupURL(dir, "b.sqlite3")
    try SnippetStore(url: db, mode: .readOnly).backup(to: backup)
    try SnippetStore(url: db).insert(Snippet(name: "B", shortcut: ";b", content: "b"))
    let agent = FakeAgent()
    let app = try model(agent, storeURL: db)
    let kept = try await app.restoreBackup(from: backup, storeURL: db)
    #expect(try SnippetStore(url: db).all().map(\.shortcut) == [";a"])
    #expect(try SnippetStore(url: kept).all().map(\.shortcut) == [";a", ";b"])
    #expect(agent.notifications == 1 && agent.stops == 1 && app.dataOperation == nil)
    // A rejected backup changes nothing and leaves the model idle.
    let junk = dir.appendingPathComponent("junk.sqlite3")
    try Data("junk".utf8).write(to: junk)
    await #expect(throws: StoreError.self) { try await app.restoreBackup(from: junk, storeURL: db) }
    #expect(try SnippetStore(url: db).all().map(\.shortcut) == [";a"] && app.dataOperation == nil && agent.notifications == 1)
}

@MainActor @Test func restoreAbortsWhenAgentShutdownCannotBeConfirmed() async throws {
    let (dir, db) = try supportFolder([Snippet(name: "Before", shortcut: ";before", content: "backup")])
    defer { try? FileManager.default.removeItem(at: dir.deletingLastPathComponent()) }
    let backup = try backupURL(dir)
    try SnippetStore(url: db, mode: .readOnly).backup(to: backup)
    try SnippetStore(url: db).insert(Snippet(name: "After", shortcut: ";after", content: "live"))
    let agent = FakeAgent(callDelay: 0.01, exitAfter: nil)
    let app = try model(agent, storeURL: db)
    app.agentStopTimeout = .milliseconds(100)
    await #expect(throws: ValidationError.self) { try await app.restoreBackup(from: backup, storeURL: db) }
    #expect(try SnippetStore(url: db).all().map(\.shortcut) == [";after", ";before"])
    #expect(agent.stops == 1 && agent.notifications == 0 && app.dataOperation == nil)
}

@MainActor @Test func archiveWorkRunsOffMainAndClearsTheProgressState() async throws {
    let (dir, db) = try supportFolder()
    defer { try? FileManager.default.removeItem(at: dir.deletingLastPathComponent()) }
    let app = try model(FakeAgent(), storeURL: db)
    #expect(try await app.performArchiveOperation { !Thread.isMainThread })
    await #expect(throws: ValidationError.self) {
        try await app.performArchiveOperation { () throws -> Int in throw ValidationError("test failure") }
    }
    #expect(app.dataOperation == nil)
}

@MainActor @Test func databaseMaintenanceRefusesAgentLifecycleAndSettingsWrites() async throws {
    let (dir, db) = try supportFolder()
    defer { try? FileManager.default.removeItem(at: dir.deletingLastPathComponent()) }
    let monitor = AgentMonitor(observe: false, isTestIsolated: { false })
    monitor.isDatabaseMaintenanceInProgress = { true }
    let actions: [(AgentMonitor) -> Void] = [{ $0.start() }, { $0.restart() }, { $0.setStartAtLogin(true) }]
    for action in actions {
        monitor.lastError = nil
        action(monitor)
        #expect(monitor.lastError == AgentMonitor.databaseMaintenanceMessage)
    }
    let blockedStart = await monitor.startAndWait()
    #expect(blockedStart == .couldNotStart(AgentMonitor.databaseMaintenanceMessage))

    let variables = TemplateData(storeURL: db, notifies: false)
    let exclusions = ExclusionsModel(storeURL: db, notifies: false)
    try #require(DataOperationLock.acquire(db))
    defer { DataOperationLock.release(db) }
    variables.setVariable("blocked", "value")
    exclusions.add(.init(bundleID: "example.blocked", name: "Blocked"))
    #expect(variables.error == AppModel.busyMessage)
    #expect(exclusions.error == AppModel.busyMessage)
}

@Test func confirmedBackupReplacementKeepsOriginalUntilNewCopyExists() throws {
    let (dir, db) = try supportFolder([Snippet(name: "First", shortcut: ";first", content: "original")])
    defer { try? FileManager.default.removeItem(at: dir.deletingLastPathComponent()) }
    let backup = try backupURL(dir)
    try ArchiveService.backup(to: backup, storeURL: db)
    let original = try Data(contentsOf: backup)
    try SnippetStore(url: db).insert(Snippet(name: "Second", shortcut: ";second", content: "new"))
    #expect(throws: StoreError.self) { try ArchiveService.backup(to: backup, storeURL: db) }
    #expect(try Data(contentsOf: backup) == original)
    let missingSource = dir.appendingPathComponent("missing.sqlite3")
    #expect(throws: StoreError.self) {
        try ArchiveService.backup(to: backup, storeURL: missingSource, replacingExisting: true)
    }
    #expect(try Data(contentsOf: backup) == original)
    #expect(throws: StoreError.self) { try ArchiveService.backup(to: db, storeURL: db, replacingExisting: true) }
    try ArchiveService.backup(to: backup, storeURL: db, replacingExisting: true)
    #expect(try ArchiveService.inspectBackup(at: backup).snippets == 2)
}
