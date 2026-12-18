import Foundation
import Testing
@testable import KeyloomAppModel
import KeyloomCore
@testable import KeyloomStorage
import KeyloomSync

// App-side maintenance (restore, Delete All) against REAL separate processes: a /usr/bin/perl child holds a real BSD
// flock on a temp agent lock or data-maintenance lock. Temp folders only: launchd, the real agent, the real agent lock,
// the real data folder and the Keychain are never touched.

/// A child process holding `flock` on `path` (exclusive or shared) until it is signalled. `ignoreTerm`: an agent
/// that never exits on SIGTERM.
private final class LockHolder: @unchecked Sendable {
    private static let script = """
        $SIG{TERM}='IGNORE' if $ARGV[2]; use Fcntl ':flock'; open(my $f, '>>', $ARGV[0]) or die;
        flock($f, ($ARGV[1] eq 'ex' ? LOCK_EX : LOCK_SH) | LOCK_NB) or exit 3; $|=1; print "held\\n"; sleep 300;
        """
    let process = Process()
    var pid: Int32 { process.processIdentifier }

    init(path: URL, exclusive: Bool, ignoreTerm: Bool = false) throws {
        try FileManager.default.createDirectory(at: path.deletingLastPathComponent(), withIntermediateDirectories: true)
        let out = Pipe()
        process.executableURL = URL(fileURLWithPath: "/usr/bin/perl")
        process.arguments = ["-e", Self.script, path.path, exclusive ? "ex" : "sh", ignoreTerm ? "1" : "0"]
        process.standardOutput = out
        process.standardInput = FileHandle.nullDevice
        process.standardError = FileHandle.nullDevice
        try process.run()
        var seen = Data()
        while !String(decoding: seen, as: UTF8.self).contains("held") {
            let chunk = out.fileHandleForReading.availableData
            guard !chunk.isEmpty else { stop(); throw ValidationError("lock holder exited before holding \(path.path)") }
            seen.append(chunk)
        }
    }

    var exitedFromSIGTERM: Bool { !process.isRunning && process.terminationReason == .uncaughtSignal && process.terminationStatus == SIGTERM }

    /// Cleanup: SIGKILL (also beats an ignored SIGTERM) and reap.
    func stop() {
        if process.isRunning { kill(pid, SIGKILL) }
        process.waitUntilExit()
    }
}

private final class CallLog: @unchecked Sendable {
    private let lock = NSLock()
    private var list: [String] = []
    var values: [String] { lock.withLock { list } }
    func add(_ value: String) { lock.withLock { list.append(value) } }
}

private final class NoRunner: SyncRunner, @unchecked Sendable {
    func runOnce() throws -> SyncSummary { SyncSummary() }
    func rotateKey() throws -> String { "code" }
    func removeDevice(_ deviceID: String) throws -> String { "code" }
}

/// A temp parent with a "Keyloom" data folder (LocalData.erase insists) holding one snippet ";a", the agent lock path
/// inside it as in production, and a backup of a different library (";b").
private struct Fixture {
    let parent = FileManager.default.temporaryDirectory.appendingPathComponent("keyloom-xproc-\(UUID().uuidString)")
    var dir: URL { parent.appendingPathComponent("Keyloom") }
    var db: URL { dir.appendingPathComponent("keyloom.sqlite3") }
    var agentLock: URL { dir.appendingPathComponent("agent.lock") }
    var backup: URL { parent.appendingPathComponent("backups/backup.sqlite3") } // D-3: not beside its source
    var maintenanceLock: URL { DatabaseMaintenanceLock.lockURL(forDatabase: db) }

    init() throws {
        try SnippetStore(url: db).insert(Snippet(name: "A", shortcut: ";a", content: "a"))
        let other = parent.appendingPathComponent("other.sqlite3")
        let source = try SnippetStore(url: other)
        try source.insert(Snippet(name: "B", shortcut: ";b", content: "b"))
        source.close()
        try FileManager.default.createDirectory(at: backup.deletingLastPathComponent(), withIntermediateDirectories: true)
        try SnippetStore(url: other, mode: .readOnly).backup(to: backup)
    }

    var keptFiles: [String] {
        ((try? FileManager.default.contentsOfDirectory(atPath: dir.path)) ?? []).filter { $0.contains(".before-restore-") }
    }
}

/// The real control path except launchd: `stop` sends SIGTERM to the agent child, `holdAgentLock` takes the real
/// flock on the temp agent lock.
@MainActor
private func app(_ fixture: Fixture, agent: LockHolder?, log: CallLog, stopTimeout: Duration = .seconds(5)) throws -> AppModel {
    let defaults = try #require(UserDefaults(suiteName: "keyloom-test-\(UUID().uuidString)"))
    let sync = SyncCoordinator(storeURL: fixture.db, keys: InMemoryKeyStore(SyncKeyring.generate()), makeRunner: { _, _, _ in NoRunner() },
                               makeWatcher: { _ in nil }, notifies: false)
    let lockURL = fixture.agentLock, pid = agent?.pid
    let control = DataOperationControl(
        holdAgentLock: {
            let held = DatabaseMaintenanceLock.tryHoldAgentLock(at: lockURL)
            log.add(held == nil ? "hold:busy" : "hold:ok")
            return held
        },
        stop: { log.add("stop"); if let pid { kill(pid, SIGTERM) } },
        canManageLoginItems: { false }, uninstallLoginItems: { log.add("uninstall") }, notifyChange: {})
    let model = AppModel(settings: AppSettings(defaults: defaults), agent: AgentMonitor(observe: false, isTestIsolated: { false }),
                         observeForms: false, sync: sync, control: control, isTestIsolated: { false })
    model.agentStopTimeout = stopTimeout
    return model
}

// MARK: agent in another process

@MainActor @Test func crossProcessRestoreWaitsForTheRealAgentToExit() async throws {
    let fixture = try Fixture()
    defer { try? FileManager.default.removeItem(at: fixture.parent) }
    let agent = try LockHolder(path: fixture.agentLock, exclusive: true)
    defer { agent.stop() }
    let log = CallLog()
    let model = try app(fixture, agent: agent, log: log)
    try await model.restoreBackup(from: fixture.backup, storeURL: fixture.db)
    agent.process.waitUntilExit()
    #expect(agent.exitedFromSIGTERM)
    #expect(Array(log.values.prefix(2)) == ["hold:busy", "stop"] && log.values.last == "hold:ok") // proof came only after exit
    #expect(try SnippetStore(url: fixture.db).all().map(\.shortcut) == [";b"]) // integrity-checked open
    #expect(fixture.keptFiles.count == 1)
}

@MainActor @Test func crossProcessDeleteAllWaitsForTheRealAgentToExit() async throws {
    let fixture = try Fixture()
    defer { try? FileManager.default.removeItem(at: fixture.parent) }
    let agent = try LockHolder(path: fixture.agentLock, exclusive: true)
    defer { agent.stop() }
    let log = CallLog()
    let model = try app(fixture, agent: agent, log: log)
    let problems = await model.deleteAllLocalData(removeSyncKey: false, removeLoginItems: false, directory: fixture.dir)
    #expect(problems.isEmpty, "\(problems)")
    agent.process.waitUntilExit()
    #expect(agent.exitedFromSIGTERM && log.values.first == "hold:busy" && log.values.contains("stop"))
    #expect(!FileManager.default.fileExists(atPath: fixture.dir.path))
    let leftovers = try FileManager.default.contentsOfDirectory(atPath: fixture.parent.path).filter { $0.hasPrefix(".Keyloom-deleting-") }
    #expect(leftovers.isEmpty)
}

@MainActor @Test func crossProcessAgentThatIgnoresSIGTERMBlocksRestoreAndDeleteAll() async throws {
    let fixture = try Fixture()
    defer { try? FileManager.default.removeItem(at: fixture.parent) }
    let agent = try LockHolder(path: fixture.agentLock, exclusive: true, ignoreTerm: true)
    defer { agent.stop() }
    let log = CallLog()
    let model = try app(fixture, agent: agent, log: log, stopTimeout: .milliseconds(400))
    let before = try Data(contentsOf: fixture.db)
    await #expect(throws: ValidationError(AppModel.agentNotStoppedMessage)) {
        try await model.restoreBackup(from: fixture.backup, storeURL: fixture.db)
    }
    let problems = await model.deleteAllLocalData(removeSyncKey: false, removeLoginItems: false, directory: fixture.dir)
    #expect(problems == [AppModel.agentNotStoppedMessage])
    #expect(agent.process.isRunning && log.values.filter { $0 == "stop" }.count == 2 && !log.values.contains("hold:ok"))
    #expect(try Data(contentsOf: fixture.db) == before && fixture.keptFiles.isEmpty)
    #expect(try SnippetStore(url: fixture.db).all().map(\.shortcut) == [";a"]) // integrity-checked open
}

// MARK: data-maintenance lock held by another process

@MainActor @Test func crossProcessSharedWriterBlocksMaintenanceUntilItExits() async throws {
    let fixture = try Fixture()
    defer { try? FileManager.default.removeItem(at: fixture.parent) }
    let agent = try LockHolder(path: fixture.agentLock, exclusive: true)
    defer { agent.stop() }
    let writer = try LockHolder(path: fixture.maintenanceLock, exclusive: false) // a CLI writer
    defer { writer.stop() }
    let log = CallLog()
    let model = try app(fixture, agent: agent, log: log)
    let before = try Data(contentsOf: fixture.db)
    let refused = await #expect(throws: ValidationError.self) { try await model.restoreBackup(from: fixture.backup, storeURL: fixture.db) }
    #expect(refused?.description.hasPrefix(DatabaseMaintenanceLock.busyMessage) == true)
    let problems = await model.deleteAllLocalData(removeSyncKey: false, removeLoginItems: false, directory: fixture.dir)
    #expect(problems == [DatabaseMaintenanceLock.busyMessage + " Nothing was deleted."])
    #expect(log.values.isEmpty && agent.process.isRunning) // the agent was never asked to stop
    #expect(try Data(contentsOf: fixture.db) == before && fixture.keptFiles.isEmpty)

    writer.stop()
    try await model.restoreBackup(from: fixture.backup, storeURL: fixture.db)
    agent.process.waitUntilExit()
    #expect(agent.exitedFromSIGTERM)
    #expect(try SnippetStore(url: fixture.db).all().map(\.shortcut) == [";b"])
    #expect(await model.deleteAllLocalData(removeSyncKey: false, removeLoginItems: false, directory: fixture.dir).isEmpty)
    #expect(!FileManager.default.fileExists(atPath: fixture.dir.path))
}

@MainActor @Test func crossProcessMaintenanceInProgressBlocksMaintenanceAndWriters() async throws {
    let fixture = try Fixture()
    defer { try? FileManager.default.removeItem(at: fixture.parent) }
    let agent = try LockHolder(path: fixture.agentLock, exclusive: true)
    defer { agent.stop() }
    let restorer = try LockHolder(path: fixture.maintenanceLock, exclusive: true) // a CLI restore in progress
    defer { restorer.stop() }
    let log = CallLog()
    let model = try app(fixture, agent: agent, log: log)
    let before = try Data(contentsOf: fixture.db)
    let refused = await #expect(throws: ValidationError.self) { try await model.restoreBackup(from: fixture.backup, storeURL: fixture.db) }
    #expect(refused?.description.hasPrefix(DatabaseMaintenanceLock.busyMessage) == true)
    let problems = await model.deleteAllLocalData(removeSyncKey: false, removeLoginItems: false, directory: fixture.dir)
    #expect(problems == [DatabaseMaintenanceLock.busyMessage + " Nothing was deleted."])
    #expect(throws: StoreError.conflict(DatabaseMaintenanceLock.busyMessage)) { try SnippetStore(url: fixture.db) }
    #expect(log.values.isEmpty && agent.process.isRunning)
    #expect(try Data(contentsOf: fixture.db) == before && fixture.keptFiles.isEmpty)

    restorer.stop()
    #expect(try SnippetStore(url: fixture.db).all().map(\.shortcut) == [";a"]) // writers open again, integrity ok
    try await model.restoreBackup(from: fixture.backup, storeURL: fixture.db)
    #expect(try SnippetStore(url: fixture.db, mode: .readOnly).all().map(\.shortcut) == [";b"])
}
