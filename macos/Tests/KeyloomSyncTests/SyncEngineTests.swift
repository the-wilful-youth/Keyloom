import Foundation
import KeyloomStorage
import Testing
@testable import KeyloomSync

private func pair(_ ids: [String], folder: URL, limits: SyncLimits = SyncLimits()) throws -> [Device] {
    let keyring = SyncKeyring.generate()
    let code = keyring.recoveryCode
    return try ids.map { Device($0, folder: folder, keyring: try SyncKeyring(recoveryCode: code), limits: limits) }
}

@discardableResult
private func sync(_ devices: Device..., rounds: Int = 1) throws -> [SyncRunResult] {
    var results: [SyncRunResult] = []
    for _ in 0..<rounds { for d in devices { results.append(try d.engine.syncOnce()) } }
    return results
}

@Test func createEditDeletePropagates() throws {
    let folder = makeTempFolder()
    let d = try pair(["A", "B"], folder: folder)
    let (a, b) = (d[0], d[1])
    a.db.edit("x", "one", kind: .snippet)
    a.db.edit("f", "folder", kind: .folder)
    a.db.edit("v", "value", kind: .variable)
    let pushed = try a.engine.syncOnce()
    #expect(pushed.pushedBundles == 1 && pushed.pushedRecords == 3 && pushed.issues.isEmpty)
    let pulled = try b.engine.syncOnce()
    #expect(pulled.applied == 3 && pulled.issues.isEmpty)
    #expect(b.db.text("x") == "one" && b.db.text("f", kind: .folder) == "folder" && b.db.text("v", kind: .variable) == "value")
    #expect(b.peer("A")?.name == "Mac A")
    #expect(b.peer("A")?.lastSequence == 3)

    a.db.edit("x", "two")
    try sync(a, b)
    #expect(b.db.text("x") == "two")

    b.db.delete("x")
    try sync(b, a)
    #expect(a.db.text("x") == nil)
    #expect(a.db.records["snippet/x"]?.deleted == true)
    #expect(a.engine.status.lastSuccess != nil && a.engine.status.lastError == nil)
}

@Test func concurrentEditsArePreservedAsConflicts() throws {
    let d = try pair(["A", "B"], folder: makeTempFolder())
    let (a, b) = (d[0], d[1])
    a.db.edit("x", "base")
    try sync(a, b)
    a.db.edit("x", "from A")
    b.db.edit("x", "from B")
    try sync(a)
    let result = try b.engine.syncOnce()
    #expect(result.conflicts.count == 1)
    #expect(b.db.text("x") == "from B") // local kept
    let conflict = try #require(try b.db.conflicts().first)
    #expect(conflict.remote.payload == Data("from A".utf8))
    #expect(b.engine.status.pendingConflicts == 1)
    try sync(a)
    #expect(try a.db.conflicts().count == 1) // A keeps its own and preserves B's
}

@Test func rerunsAndRedeliveryAreIdempotent() throws {
    let folder = makeTempFolder()
    let d = try pair(["A", "B"], folder: folder)
    let (a, b) = (d[0], d[1])
    a.db.edit("x", "one"); a.db.edit("y", "two")
    try sync(a, b)
    let manifest = try Data(contentsOf: deviceDir(folder, "A").appendingPathComponent("manifest.klsm"))

    let again = try sync(a, b)
    #expect(again.allSatisfy { $0.pushedBundles == 0 && $0.applied == 0 && $0.issues.isEmpty })
    #expect(try Data(contentsOf: deviceDir(folder, "A").appendingPathComponent("manifest.klsm")) == manifest) // no rewrite

    // Interrupted run before the peer state was saved: the bundle is applied again, harmlessly.
    var peer = try #require(b.peer("A"))
    peer.lastSequence = 0
    try b.db.upsertPeer(peer)
    let redelivered = try b.engine.syncOnce()
    #expect(redelivered.unchanged == 2 && redelivered.applied == 0 && redelivered.conflicts.isEmpty)
    #expect(b.peer("A")?.lastSequence == 2)
}

@Test func partialTempAndForeignFilesAreIgnored() throws {
    let folder = makeTempFolder()
    let d = try pair(["A", "B"], folder: folder)
    let (a, b) = (d[0], d[1])
    a.db.edit("x", "one")
    try sync(a)
    let bundles = deviceDir(folder, "A").appendingPathComponent("bundles")
    for junk in [".9.klsb.1234.tmp", "9 2.klsb", "009.klsb", "1 (conflicted copy).klsb", "notes.txt", ".DS_Store"] {
        try Data("garbage".utf8).write(to: bundles.appendingPathComponent(junk))
    }
    try FileManager.default.createDirectory(at: folder.appendingPathComponent("keyloom-sync/v1/devices/.hidden"), withIntermediateDirectories: true)
    let result = try b.engine.syncOnce()
    #expect(result.issues.isEmpty && result.applied == 1)
    #expect(try a.transport.bundleSequences(deviceID: "A") == [1])
}

@Test func manifestTamperingAndRollbackAreDetected() throws {
    let folder = makeTempFolder()
    let d = try pair(["A", "B"], folder: folder)
    let (a, b) = (d[0], d[1])
    let manifestURL = deviceDir(folder, "A").appendingPathComponent("manifest.klsm")
    a.db.edit("x", "one")
    try sync(a, b)
    let old = try Data(contentsOf: manifestURL)
    a.db.edit("x", "two")
    try sync(a, b)
    let current = try Data(contentsOf: manifestURL)

    try flipByte(current, at: current.count - 5).write(to: manifestURL)
    var result = try b.engine.syncOnce()
    #expect(result.issues == [SyncIssue(deviceID: "A", error: .authenticationFailed)])

    try old.write(to: manifestURL) // authentic but stale
    result = try b.engine.syncOnce()
    #expect(result.issues == [SyncIssue(deviceID: "A", error: .manifestRollback(deviceID: "A", manifest: 1, lastApplied: 2))])
    #expect(b.peer("A")?.lastSequence == 2)
    #expect(b.engine.status.lastError == .manifestRollback(deviceID: "A", manifest: 1, lastApplied: 2))
}

@Test func replayedAndMisplacedBundlesAreRejected() throws {
    let folder = makeTempFolder()
    let d = try pair(["A", "B", "C"], folder: folder)
    let (a, b, c) = (d[0], d[1], d[2])
    a.db.edit("x", "one")
    try sync(a)
    a.db.edit("x", "two")
    try sync(a, b, c)
    #expect(b.peer("A")?.lastSequence == 2)

    // Old bundle 1 renamed to look new.
    let aBundles = deviceDir(folder, "A").appendingPathComponent("bundles")
    try FileManager.default.copyItem(at: aBundles.appendingPathComponent("1.klsb"), to: aBundles.appendingPathComponent("5.klsb"))
    var result = try b.engine.syncOnce()
    #expect(result.issues == [SyncIssue(deviceID: "A", error: .sequenceMismatch(expected: 5, found: 1))])
    #expect(b.db.text("x") == "two" && b.peer("A")?.lastSequence == 2)
    try FileManager.default.removeItem(at: aBundles.appendingPathComponent("5.klsb"))

    // A's bundle planted in C's folder.
    let cBundles = deviceDir(folder, "C").appendingPathComponent("bundles")
    try FileManager.default.createDirectory(at: cBundles, withIntermediateDirectories: true)
    try FileManager.default.copyItem(at: aBundles.appendingPathComponent("2.klsb"), to: cBundles.appendingPathComponent("2.klsb"))
    result = try b.engine.syncOnce()
    #expect(result.issues == [SyncIssue(deviceID: "C", error: .deviceMismatch(expected: "C", found: "A"))])

}

@Test func missingBundleStopsAtGapUntilItArrives() throws {
    let folder = makeTempFolder()
    let d = try pair(["A", "B"], folder: folder)
    let (a, b) = (d[0], d[1])
    for i in 1...3 { a.db.edit("s\(i)", "v\(i)"); try sync(a) }
    let bundles = deviceDir(folder, "A").appendingPathComponent("bundles")
    let aside = folder.appendingPathComponent("aside.klsb")
    try FileManager.default.moveItem(at: bundles.appendingPathComponent("2.klsb"), to: aside)
    var result = try b.engine.syncOnce()
    #expect(result.issues == [SyncIssue(deviceID: "A", error: .gap(deviceID: "A", lastApplied: 1, bundlePrevious: 2))])
    #expect(b.db.text("s1") == "v1" && b.db.text("s3") == nil)
    try FileManager.default.moveItem(at: aside, to: bundles.appendingPathComponent("2.klsb"))
    result = try b.engine.syncOnce()
    #expect(result.issues.isEmpty && b.db.text("s3") == "v3")
}

@Test func threeDevicesConverge() throws {
    let d = try pair(["A", "B", "C"], folder: makeTempFolder())
    let (a, b, c) = (d[0], d[1], d[2])
    a.db.edit("a", "from A"); b.db.edit("b", "from B"); c.db.edit("c", "from C")
    try sync(a, b, c, rounds: 2)
    for dev in d { #expect(dev.db.text("a") == "from A" && dev.db.text("b") == "from B" && dev.db.text("c") == "from C") }
    c.db.delete("a")
    b.db.edit("b", "B edited")
    try sync(c, b, a, rounds: 2)
    for dev in d { #expect(dev.db.text("a") == nil && dev.db.text("b") == "B edited") }
    for dev in d { #expect(try dev.db.conflicts().isEmpty) }
}

@Test func workPerRunIsBounded() throws {
    var limits = SyncLimits()
    limits.maxRecordsPerBundle = 2
    limits.maxBundlesPushedPerRun = 2
    limits.maxBundlesPulledPerRun = 2
    let d = try pair(["A", "B"], folder: makeTempFolder(), limits: limits)
    let (a, b) = (d[0], d[1])
    for i in 1...5 { a.db.edit("s\(i)", "v\(i)") }
    var r = try a.engine.syncOnce()
    #expect(r.pushedBundles == 2 && r.pushedRecords == 4 && r.hasMore)
    r = try a.engine.syncOnce()
    #expect(r.pushedBundles == 1 && !r.hasMore)
    r = try b.engine.syncOnce()
    #expect(r.applied == 4 && r.hasMore)
    r = try b.engine.syncOnce()
    #expect(r.applied == 1 && !r.hasMore)
    #expect(b.db.text("s5") == "v5")
}

@Test func wipedFolderIsRepopulated() throws {
    let folder = makeTempFolder()
    let d = try pair(["A", "B"], folder: folder)
    let (a, b) = (d[0], d[1])
    a.db.edit("x", "one"); a.db.edit("y", "two")
    try sync(a, b)
    try FileManager.default.removeItem(at: deviceDir(folder, "A"))
    let r = try a.engine.syncOnce()
    #expect(r.pushedRecords == 2 && r.issues.isEmpty)
    let c = Device("C", folder: folder, keyring: try #require(try a.keys.load()))
    try sync(c)
    #expect(c.db.text("x") == "one" && c.db.text("y") == "two")
    #expect(try b.engine.syncOnce().issues.isEmpty) // B already had it all
}

@Test func keyRotationKeepsOldBundlesReadableAndLocksOutRemovedDevice() throws {
    let folder = makeTempFolder()
    let d = try pair(["A", "B", "C"], folder: folder)
    let (a, b, c) = (d[0], d[1], d[2])
    a.db.edit("x", "old key")
    try sync(a, b, c)

    let code = try a.engine.removeDevice("C")
    #expect(a.peer("C")?.removed == true)
    a.db.edit("y", "new key")
    try sync(a)

    // B hasn't entered the new code yet: it can read nothing new from A.
    var r = try b.engine.syncOnce()
    #expect(r.issues.contains(SyncIssue(deviceID: "A", error: .unknownKey(2))))
    try b.keys.save(try #require(try b.keys.load()).adopting(recoveryCode: code))
    r = try b.engine.syncOnce()
    #expect(r.issues.isEmpty && b.db.text("y") == "new key")

    // A Mac paired after the rotation reads epoch-1 bundles via the retired keys in a current-key manifest.
    let e = Device("E", folder: folder, keyring: try SyncKeyring(recoveryCode: code))
    r = try e.engine.syncOnce()
    #expect(r.issues.isEmpty)
    #expect(e.db.text("x") == "old key" && e.db.text("y") == "new key")
    #expect(try e.keys.load()?.keyIDs == [1, 2])

    // The removed Mac keeps writing with the old key: A ignores its folder; C can't read new data.
    c.db.edit("z", "from removed")
    r = try c.engine.syncOnce()
    #expect(r.issues.contains(SyncIssue(deviceID: "A", error: .unknownKey(2))))
    #expect(c.db.text("y") == nil)
    r = try a.engine.syncOnce()
    #expect(r.issues.isEmpty && a.db.text("z") == nil)
}

/// A removed Mac still holds the old key. Once a peer is known to use the new epoch, an old-epoch bundle planted in its
/// folder (huge sequence, previous 0) is rejected: no forged record, and the peer's real later edits still apply.
@Test func removedDeviceCannotForgeOldEpochBundlesForAPeerOnTheNewKey() throws {
    let folder = makeTempFolder()
    let d = try pair(["A", "B", "C"], folder: folder)
    let (a, b, c) = (d[0], d[1], d[2])
    b.db.edit("x", "from B")
    try sync(b, a, c)

    let code = try a.engine.removeDevice("C")
    try b.keys.save(try #require(try b.keys.load()).adopting(recoveryCode: code))
    try sync(b, a) // B writes a new-epoch manifest; A, caught up, learns B uses epoch 2
    #expect(a.peer("B")?.keyEpoch == 2)
    let applied = try #require(a.peer("B")).lastSequence

    let forged = SyncRecord(kind: .snippet, id: "evil", revision: 1, modifiedAt: Date(), deviceID: "B", deleted: false,
                            payload: Data("forged".utf8))
    try c.transport.writeBundle(try SyncBundle.encode(records: [forged], deviceID: "B", sequence: 999_999_999, previous: 0,
                                                      createdAt: Date(), keyring: try #require(try c.keys.load())),
                                deviceID: "B", sequence: 999_999_999)
    var r = try a.engine.syncOnce()
    #expect(r.issues.contains(SyncIssue(deviceID: "B", error: .retiredKey(deviceID: "B", keyID: 1, peerEpoch: 2))))
    #expect(a.db.text("evil") == nil && a.peer("B")?.lastSequence == applied)

    b.db.edit("y", "real edit")
    try sync(b)
    r = try a.engine.syncOnce()
    #expect(a.db.text("y") == "real edit" && a.db.text("evil") == nil)
}

@Test func syncWithoutKeysFails() throws {
    let db = FakeDatabase("A")
    let engine = SyncEngine(store: db, transport: FolderTransport(url: makeTempFolder()), keys: InMemoryKeyStore())
    #expect(throws: SyncError.noKeys) { try engine.syncOnce() }
    #expect(engine.status.lastError == .noKeys)
    let bad = SyncEngine(store: FakeDatabase("../x"), transport: FolderTransport(url: makeTempFolder()),
                         keys: InMemoryKeyStore(.generate()))
    #expect(throws: SyncError.invalidDeviceID("../x")) { try bad.syncOnce() }
}

@Test func folderWatcherFiresOnPeerWrites() throws {
    let folder = makeTempFolder()
    let d = try pair(["A", "B"], folder: folder)
    let (a, b) = (d[0], d[1])
    let events = DispatchSemaphore(value: 0)
    try a.transport.startWatching { events.signal() }
    defer { a.transport.stopWatching() }

    b.db.edit("x", "one")
    try sync(b) // creates B's folder, bundle and manifest
    #expect(events.wait(timeout: .now() + 5) == .success)
    while events.wait(timeout: .now() + 0.5) == .success {} // drain the burst

    b.db.edit("x", "two")
    try sync(b) // writes into B/bundles, watched after the re-arm
    #expect(events.wait(timeout: .now() + 5) == .success)
    a.transport.stopWatching()
    while events.wait(timeout: .now() + 0.3) == .success {}
    b.db.edit("x", "three")
    try sync(b)
    #expect(events.wait(timeout: .now() + 1) == .timedOut)
}
