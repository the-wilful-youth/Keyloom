import Foundation
import Testing
@testable import KeyloomAppModel
import KeyloomCore
import KeyloomStorage
import KeyloomSync

private func tempStore() throws -> URL {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent("keyloom-sync-\(UUID().uuidString)")
    let url = dir.appendingPathComponent("keyloom.sqlite3")
    _ = try SnippetStore(url: url)
    return url
}

@Test func syncSettingsRoundTripIsOwnerOnlyAndReadsTheCLIFormat() throws {
    let store = try tempStore()
    #expect(try SyncSettings.load(storeURL: store) == nil)
    let s = SyncSettings(folder: "/tmp/x", enabled: true, lastAttempt: Date(timeIntervalSince1970: 1_000), lastError: "boom")
    try s.save(storeURL: store)
    let file = SyncSettings.url(forStore: store)
    #expect(try FileManager.default.attributesOfItem(atPath: file.path)[.posixPermissions] as? Int == 0o600)
    #expect(try SyncSettings.load(storeURL: store) == s)
    // Exactly what `keyloom sync setup` writes (KeyloomCLI SyncConfig: iso8601 dates, sorted keys).
    try OwnerOnlyFile.write(Data(#"{"enabled":false,"folder":"/Volumes/Share","lastSuccess":"2026-12-01T10:00:00Z"}"#.utf8), to: file)
    let cli = try #require(try SyncSettings.load(storeURL: store))
    #expect(cli.folder == "/Volumes/Share" && !cli.enabled && cli.lastSuccess == ISO8601DateFormatter().date(from: "2026-12-01T10:00:00Z"))
    try Data("not json".utf8).write(to: file)
    #expect(throws: (any Error).self) { try SyncSettings.load(storeURL: store) }
}

/// Counts runs; the first run blocks until released, so requests arrive while it is active.
private final class FakeRunner: SyncRunner, @unchecked Sendable {
    let lock = NSLock()
    var runs = 0
    var moreRuns: Int
    let gate = DispatchSemaphore(value: 0)
    var blockFirst: Bool
    let applied: Int
    init(blockFirst: Bool, moreRuns: Int = 0, applied: Int = 0) { self.blockFirst = blockFirst; self.moreRuns = moreRuns; self.applied = applied }
    func runOnce() throws -> SyncSummary {
        lock.lock(); runs += 1; let first = runs == 1; let more = moreRuns > 0; moreRuns -= 1; lock.unlock()
        if first && blockFirst { gate.wait() }
        return SyncSummary(applied: applied, hasMore: more)
    }
    func rotateKey() throws -> String { "code" }
    func removeDevice(_ deviceID: String) throws -> String { "code" }
}

@MainActor
private func coordinator(_ runner: FakeRunner) throws -> SyncCoordinator {
    let store = try tempStore()
    try SyncSettings(folder: NSTemporaryDirectory(), enabled: true).save(storeURL: store)
    let c = SyncCoordinator(storeURL: store, keys: InMemoryKeyStore(), makeRunner: { _, _, _ in runner },
                            makeWatcher: { _ in nil }, notifies: false)
    c.refresh()
    return c
}

@MainActor @Test func syncRequestsCoalesceIntoOneActiveAndOnePending() async throws {
    let runner = FakeRunner(blockFirst: true)
    let c = try coordinator(runner)
    c.requestSync()
    #expect(c.isRunning)
    c.requestSync(); c.requestSync(); c.requestSync()                    // a burst while running: one pending run
    runner.gate.signal()
    await c.waitUntilIdle()
    #expect(runner.runs == 2 && c.runCount == 2 && !c.isRunning)
    #expect(c.settings?.lastSuccess != nil && c.settings?.lastError == nil)
}

@MainActor @Test func localWriteRightAfterAnApplyingRunStillSchedulesASync() async throws {
    let runner = FakeRunner(blockFirst: false, applied: 1)
    let url = try tempStore()
    try SyncSettings(folder: NSTemporaryDirectory(), enabled: true).save(storeURL: url)
    let c = SyncCoordinator(storeURL: url, keys: InMemoryKeyStore(), makeRunner: { _, _, _ in runner },
                            makeWatcher: { _ in nil }, notifies: false)
    let fixedNow = Date(timeIntervalSince1970: 1_000_000)
    c.now = { fixedNow }
    c.requestSync()
    await c.waitUntilIdle()
    #expect(!c.localChangeNotified()) // our own post after applying: ignored
    let store = try SnippetStore(url: url)
    try store.insert(Snippet(name: "T", shortcut: ";t", content: "x")) // a save inside the 1 s quiet window
    store.close()
    #expect(c.localChangeNotified())
}

@MainActor @Test func databaseMaintenanceDrainsSyncAndSuppressesNewWriters() async throws {
    let runner = FakeRunner(blockFirst: true)
    let c = try coordinator(runner)
    c.requestSync()
    c.requestSync()
    let release = Task { @MainActor in
        c.requestSync()
        runner.gate.signal()
    }
    await c.beginDatabaseMaintenance()
    await release.value
    #expect(c.runCount == 1 && !c.isRunning)
    await #expect(throws: ValidationError.self) { try await c.rotateKey() }
    c.requestSync()
    #expect(!c.isRunning)
    c.endDatabaseMaintenance() // resumes by itself: same configuration as before
    await c.waitUntilIdle()
    #expect(c.runCount == 2)
    await c.beginDatabaseMaintenance()
    try c.disable(forgetKey: false)
    #expect(!c.isEnabled)
    c.endDatabaseMaintenance()
}

@MainActor @Test func hasMoreLoopsAreBoundedAndDisabledSyncDoesNothing() async throws {
    let runner = FakeRunner(blockFirst: false, moreRuns: 1_000)
    let c = try coordinator(runner)
    c.requestSync()
    await c.waitUntilIdle()
    #expect(runner.runs == SyncCoordinator.maxRunsPerTrigger)
    try c.disable(forgetKey: false)
    c.requestSync()
    #expect(!c.isRunning && runner.runs == SyncCoordinator.maxRunsPerTrigger && c.settings?.enabled == false)
}

@MainActor @Test func setUpAndJoinWithARealEngine() async throws {
    let folder = FileManager.default.temporaryDirectory.appendingPathComponent("keyloom-folder-\(UUID().uuidString)")
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    let storeA = try tempStore(), keysA = InMemoryKeyStore()
    let a = SyncCoordinator(storeURL: storeA, keys: keysA, makeWatcher: { _ in nil }, notifies: false)
    let s = try SnippetStore(url: storeA)
    try s.insert(Snippet(name: "Sig", shortcut: ";sig", content: "Best"))
    s.close()
    let code = try a.setUp(folder: folder, deviceName: "A")
    await a.waitUntilIdle()
    #expect(a.isEnabled && a.deviceName == "A" && a.settings?.lastError == nil && a.recoveryCode() == code)
    #expect(throws: (any Error).self) { try a.setUp(folder: folder, deviceName: "again") } // already on

    let storeB = try tempStore()
    let b = SyncCoordinator(storeURL: storeB, keys: InMemoryKeyStore(), makeWatcher: { _ in nil }, notifies: false)
    #expect(throws: (any Error).self) { try b.join(folder: folder, recoveryCode: "nonsense", deviceName: "B") }
    try b.join(folder: folder, recoveryCode: code, deviceName: "B")
    await b.waitUntilIdle()
    #expect(try SnippetStore(url: storeB).find(";sig")?.content == "Best")
    let newCode = try await b.rotateKey()
    #expect(newCode != code)
}

@Test func conflictItemsDecodeBothSidesAndMaskSensitiveValues() throws {
    let e = JSONEncoder(); e.dateEncodingStrategy = .millisecondsSince1970
    let snippet = Snippet(name: "Sig", shortcut: ";sig", content: "Mine")
    var theirs = snippet; theirs.content = "Theirs"
    let local = SyncRecord(kind: .snippet, id: snippet.id.uuidString, revision: 2, modifiedAt: Date(), deviceID: "me", deleted: false,
                           payload: try e.encode(snippet))
    let remote = SyncRecord(kind: .snippet, id: snippet.id.uuidString, revision: 3, modifiedAt: Date(), deviceID: "peer", deleted: false,
                            payload: try e.encode(theirs))
    let item = ConflictItem(SyncConflict(id: UUID(), kind: .snippet, recordID: remote.id, local: local, remote: remote, detectedAt: Date()),
                            deviceNames: ["peer": "Work Mac"])
    #expect(item.local?.title == ";sig" && item.local?.lines.contains("Mine") == true)
    #expect(item.remote.lines.contains("Theirs") && item.remote.device == "Work Mac" && item.canKeepBoth)

    let variable = SyncRecord(kind: .variable, id: "token", revision: 1, modifiedAt: Date(), deviceID: "peer", deleted: false,
                              payload: Data(#"{"name":"token","value":"s3cret","sensitive":true}"#.utf8))
    let v = ConflictItem(SyncConflict(id: UUID(), kind: .variable, recordID: "token", local: nil, remote: variable, detectedAt: Date()))
    #expect(v.remote.title == "token" && !v.remote.lines.joined().contains("s3cret") && !v.canKeepBoth && v.local == nil)

    let tomb = SyncRecord(kind: .snippet, id: snippet.id.uuidString, revision: 4, modifiedAt: Date(), deviceID: "peer", deleted: true, payload: nil)
    let t = ConflictItem(SyncConflict(id: UUID(), kind: .snippet, recordID: tomb.id, local: local, remote: tomb, detectedAt: Date()))
    #expect(t.remote.deleted && !t.canKeepBoth)
}

/// I-4: the CLI disables sync or moves it to another folder while the app runs; the next trigger must use the file.
@MainActor @Test func requestSyncRereadsSettingsAndRewatchesTheFolder() async throws {
    let store = try tempStore()
    let root = store.deletingLastPathComponent()
    let a = root.appendingPathComponent("A").path, b = root.appendingPathComponent("B").path
    for f in [a, b] { try FileManager.default.createDirectory(atPath: f, withIntermediateDirectories: true) }
    try SyncSettings(folder: a, enabled: true).save(storeURL: store)
    final class Folders: @unchecked Sendable { let lock = NSLock(); var used: [String] = [] }
    let folders = Folders()
    let c = SyncCoordinator(storeURL: store, keys: InMemoryKeyStore(),
                            makeRunner: { s, _, _ in folders.lock.withLock { folders.used.append(s.folder) }; return FakeRunner(blockFirst: false) },
                            makeWatcher: { FolderTransport(url: $0) }, notifies: false)
    c.activate()
    await c.waitUntilIdle()
    #expect(c.watchedFolder == a && folders.lock.withLock { folders.used } == [a])

    try SyncSettings(folder: b, enabled: true).save(storeURL: store)          // `keyloom sync setup` elsewhere
    folders.lock.withLock { folders.used = [] }
    c.requestSync()
    await c.waitUntilIdle()
    #expect(c.watchedFolder == b && !folders.lock.withLock { folders.used }.contains(a))

    try SyncSettings(folder: b, enabled: false).save(storeURL: store)         // `keyloom sync disable`
    folders.lock.withLock { folders.used = [] }
    c.requestSync()
    #expect(!c.isRunning && c.watchedFolder == nil && c.settings?.enabled == false)
    #expect(folders.lock.withLock { folders.used }.isEmpty)
}

/// A run in flight when maintenance starts saves a merged keyring (a peer rotated the key), as SyncEngine.pull does.
private final class KeyMergingRunner: SyncRunner, @unchecked Sendable {
    let gate = DispatchSemaphore(value: 0)
    let keys: InMemoryKeyStore
    private let lock = NSLock()
    private var count = 0
    var runs: Int { lock.withLock { count } }
    init(keys: InMemoryKeyStore) { self.keys = keys }
    func runOnce() throws -> SyncSummary {
        let first = lock.withLock { count += 1; return count == 1 }
        if first { gate.wait(); try keys.save(SyncKeyring.generate()) }
        return SyncSummary(applied: 0, hasMore: false)
    }
    func rotateKey() throws -> String { "code" }
    func removeDevice(_ deviceID: String) throws -> String { "code" }
}

@MainActor @Test func keyChangedByADrainedRunDoesNotPauseSyncAfterMaintenance() async throws {
    let store = try tempStore()
    defer { try? FileManager.default.removeItem(at: store.deletingLastPathComponent()) }
    try SyncSettings(folder: NSTemporaryDirectory(), enabled: true).save(storeURL: store)
    let keys = InMemoryKeyStore(SyncKeyring.generate())
    let runner = KeyMergingRunner(keys: keys)
    let c = SyncCoordinator(storeURL: store, keys: keys, makeRunner: { _, _, _ in runner }, makeWatcher: { _ in nil }, notifies: false)
    c.refresh()
    c.requestSync()
    #expect(c.isRunning)
    let release = Task { @MainActor in runner.gate.signal() } // runs once maintenance is waiting for the run
    await c.beginDatabaseMaintenance()
    _ = await release.value // signal() returns an Int; only the ordering matters
    c.endDatabaseMaintenance()
    await c.waitUntilIdle()
    #expect(c.error == nil && runner.runs == 2) // resumed by itself: the key changed before maintenance excluded work
}
