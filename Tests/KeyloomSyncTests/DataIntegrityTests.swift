import Foundation
import os
import KeyloomCore
import KeyloomStorage
import SQLite3
import Testing
@testable import KeyloomSync

// Phase 10 data-integrity checks: real SnippetStores (temp databases) + SyncEngine + FolderTransport (temp folder).
// Every multi-device result here is SIMULATED (same Mac, separate databases/folders), not real cross-device validation.

/// One simulated Mac: its own database in its own temp directory, the shared folder, an in-memory keyring.
final class Mac {
    let store: SnippetStore
    let keys: InMemoryKeyStore
    var transport: SyncTransport
    var engine: SyncEngine
    let name: String

    init(_ name: String, folder: URL, code: String?) throws {
        self.name = name
        store = try SnippetStore(url: makeTempFolder().appendingPathComponent("keyloom.sqlite3"))
        keys = InMemoryKeyStore(try code.map { try SyncKeyring(recoveryCode: $0) })
        transport = FolderTransport(url: folder)
        engine = SyncEngine(store: store, transport: transport, keys: keys, deviceName: name)
    }

    func use(_ transport: SyncTransport, store db: SyncDatabase? = nil) {
        self.transport = transport
        engine = SyncEngine(store: db ?? store, transport: transport, keys: keys, deviceName: name)
    }

    func snippet(_ shortcut: String) throws -> Snippet? { try store.all().first { $0.shortcut == shortcut } }

    func edit(_ shortcut: String, _ content: String) throws {
        var s = try #require(try snippet(shortcut))
        s.content = content
        try store.update(s)
    }

    @discardableResult
    func sync(expectClean: Bool = true) throws -> SyncRunResult {
        let r = try engine.syncOnce()
        if expectClean { #expect(r.issues.isEmpty, "\(name): \(r.issues)") }
        return r
    }

    /// Every text this device still holds for the record: live, stored conflict copies (both sides), conflict-copy snippets.
    func allTexts() throws -> Set<String> {
        var out = Set(try store.all().map(\.content))
        let d = JSONDecoder(); d.dateDecodingStrategy = .millisecondsSince1970
        for c in try store.conflicts() {
            for r in [c.remote, c.local].compactMap({ $0 }) {
                guard let p = r.payload else { continue }
                if r.kind == .snippet, let s = try? d.decode(Snippet.self, from: p) { out.insert(s.content) }
                if r.kind == .variable, let v = try? JSONSerialization.jsonObject(with: p) as? [String: Any], let value = v["value"] as? String {
                    out.insert(value)
                }
            }
        }
        for (_, v) in try store.variables() { out.insert(v) }
        return out
    }

    func liveState() throws -> [String] {
        var lines: [String] = try store.all().map { "\($0.id)|\($0.shortcut)|\($0.content)|\($0.folder ?? "-")|\($0.enabled)" }.sorted()
        lines += try store.folders().map { "folder|\($0.id)|\($0.name)" }.sorted()
        lines += try store.variableEntries().filter(\.synced).map { "var|\($0.name)|\($0.value)" }
        return lines
    }
}

/// Three (or n) Macs paired through one temp folder, returned sorted by device id so pull order is known
/// (the engine pulls peers in device-id order).
func macs(_ n: Int, folder: URL = makeTempFolder()) throws -> [Mac] {
    let code = SyncKeyring.generate().recoveryCode
    return try (0..<n).map { try Mac("Mac \($0)", folder: folder, code: code) }.sorted { $0.store.syncDeviceID < $1.store.syncDeviceID }
}

/// Runs every device until a full round changes nothing (bounded).
func settle(_ devices: [Mac], rounds: Int = 6) throws {
    for _ in 0..<rounds {
        var quiet = true
        for d in devices {
            let r = try d.sync(expectClean: false)
            if r.pushedBundles > 0 || r.applied > 0 || !r.conflicts.isEmpty { quiet = false }
        }
        if quiet { return }
    }
}

func resolveAll(_ m: Mac, _ resolution: SyncConflictResolution) throws {
    for c in try m.store.conflicts() { try m.store.resolveConflict(c.id, resolution: resolution) }
}

/// Simulates lost peer bookkeeping (upsertPeer never moves backwards by design).
func resetPeerSequences(_ store: SnippetStore) throws {
    var db: OpaquePointer?
    #expect(sqlite3_open_v2(store.url.path, &db, SQLITE_OPEN_READWRITE, nil) == SQLITE_OK)
    #expect(sqlite3_exec(db, "UPDATE sync_peers SET last_sequence = 0", nil, nil, nil) == SQLITE_OK)
    sqlite3_close(db)
}

// MARK: 1. offline

@Test func offlineEverythingLocalWorksWithoutSyncSetup() throws {
    let folder = makeTempFolder()
    let m = try Mac("Offline", folder: folder, code: nil)
    let f = try m.store.createFolder("Work")
    try m.store.insert(Snippet(name: "Sig", shortcut: ";sig", content: "Regards", folder: "Work"))
    try m.store.insert(Snippet(name: "T", shortcut: ";t", content: "Hi {var:who} #{counter:n}", isTemplate: true))
    try m.edit(";sig", "Best")
    try m.store.renameFolder(id: f.id, to: "Office")
    try m.store.setVariable("who", to: "Ann")
    try m.store.beginTransaction(); _ = try m.store.reserveCounter("n"); try m.store.commit()
    #expect(try m.store.search("best").count == 1 && m.store.indexEntries().count == 2)
    let archive = try m.store.exportArchive(variableNames: ["who"], includeCounters: true)
    #expect(archive.snippets.count == 2 && archive.counters?["n"] == 1)
    let backup = makeTempFolder().appendingPathComponent("b.sqlite3")
    try m.store.backup(to: backup)
    #expect(try SnippetStore.validateBackup(at: backup).snippets == 2)
    try m.store.delete(id: try #require(try m.snippet(";t")).id)
    #expect(try m.store.all().map(\.content) == ["Best"])
    // Sync without a key refuses to start and writes nothing anywhere.
    #expect(throws: SyncError.noKeys) { try m.engine.syncOnce() }
    #expect(try FileManager.default.contentsOfDirectory(atPath: folder.path).isEmpty)
    #expect(try m.store.all().first?.folder == "Office")
}

// MARK: 2. pairing

@Test func pairingAcceptsCodeVariantsAndRejectsAWrongCodeWithoutSideEffects() throws {
    let folder = makeTempFolder()
    let code = SyncKeyring.generate().recoveryCode
    let a = try Mac("A", folder: folder, code: code)
    let b = try Mac("B", folder: folder, code: code.lowercased().replacingOccurrences(of: "-", with: " "))
    let c = try Mac("C", folder: folder, code: "  " + code.replacingOccurrences(of: "-", with: "").replacingOccurrences(of: "0", with: "o")
                        .replacingOccurrences(of: "1", with: "l") + "\n")
    #expect(try b.keys.load() == a.keys.load() && c.keys.load() == a.keys.load())

    // One wrong character (checksum), truncation and a foreign character are refused before anything is stored.
    var chars = Array(code)
    let i = chars.firstIndex { $0 != "-" }!
    chars[i] = chars[i] == "A" ? "B" : "A"
    for bad in [String(chars), String(code.dropLast(4)), code.replacingOccurrences(of: code.prefix(1), with: "U")] {
        #expect(throws: (any Error).self) { try SyncKeyring(recoveryCode: bad) }
    }
    let d = try Mac("D", folder: folder, code: nil) // what a failed join leaves: no keyring
    #expect(try d.keys.load() == nil)
    #expect(throws: SyncError.noKeys) { try d.engine.syncOnce() }

    try a.store.insert(Snippet(name: "x", shortcut: ";x", content: "shared"))
    try settle([a, b, c, d].filter { (try? $0.keys.load()) != nil })
    #expect(try b.snippet(";x")?.content == "shared" && c.snippet(";x")?.content == "shared")
    #expect(try d.store.all().isEmpty)
    #expect(!FileManager.default.fileExists(atPath: deviceDir(folder, d.store.syncDeviceID).path))
}

// MARK: 3. encryption at rest in the folder

@Test func folderFilesHoldNoPlaintextAndTamperingIsDetected() throws {
    let folder = makeTempFolder()
    let code = SyncKeyring.generate().recoveryCode
    let a = try Mac("DeviceNameMarkerQ7", folder: folder, code: code)
    let b = try Mac("B", folder: folder, code: code)
    let markers = ["ContentMarkerZ9", "NameMarkerK4", ";shortcutmarker", "DescriptionMarkerW2", "FolderMarkerJ5", "VariableMarkerX3"]
    try a.store.insert(Snippet(name: "NameMarkerK4", shortcut: ";shortcutmarker", content: "ContentMarkerZ9 " + String(repeating: "pad ", count: 400),
                               description: "DescriptionMarkerW2", folder: "FolderMarkerJ5"))
    try a.store.setVariable("varmarker", to: "VariableMarkerX3")
    try a.store.setVariableFlags(name: "varmarker", synced: true, sensitive: false)
    try a.sync(); try b.sync()
    #expect(try b.store.variables()["varmarker"] == "VariableMarkerX3")

    var files: [URL] = []
    let walker = FileManager.default.enumerator(at: folder, includingPropertiesForKeys: nil)!
    for case let url as URL in walker where !url.hasDirectoryPath { files.append(url) }
    #expect(files.count >= 3) // two manifests and A's bundle
    for file in files {
        let bytes = try Data(contentsOf: file)
        for marker in markers + ["DeviceNameMarkerQ7", "varmarker"] {
            for encoding in [String.Encoding.utf8, .utf16LittleEndian, .utf16BigEndian] {
                #expect(bytes.range(of: marker.data(using: encoding)!) == nil, "\(marker) in \(file.lastPathComponent)")
            }
        }
    }

    // Tamper with a new bundle: B reports it, applies nothing, and recovers once the genuine file is back.
    try a.edit(";shortcutmarker", "second")
    let r = try a.sync()
    #expect(r.pushedBundles == 1)
    let bundles = deviceDir(folder, a.store.syncDeviceID).appendingPathComponent("bundles")
    let newest = try FileManager.default.contentsOfDirectory(atPath: bundles.path).compactMap { Int64($0.dropLast(5)) }.max()!
    let file = bundles.appendingPathComponent("\(newest).klsb")
    let genuine = try Data(contentsOf: file)
    try flipByte(genuine, at: genuine.count - 20).write(to: file)
    let bad = try b.sync(expectClean: false)
    #expect(bad.issues.map(\.error) == [.authenticationFailed] && bad.applied == 0)
    #expect(try b.snippet(";shortcutmarker")?.content.hasPrefix("ContentMarkerZ9") == true)
    try genuine.write(to: file)
    #expect(try b.sync().applied == 1)
    #expect(try b.snippet(";shortcutmarker")?.content == "second")
}

// MARK: 4. concurrent edits across three devices

@Test func unpushedLocalEditsAreNeverOverwrittenByACollidingRevision() throws {
    // Regression (P0): revision numbers collide across devices. A had two unpushed edits (revision 3) when B's edit
    // built on C's revision 3 arrived; "baseRevision == local revision" alone made A apply it and lose its edits.
    let (a, b, c) = try { let m = try macs(3); return (m[0], m[1], m[2]) }()
    try c.store.insert(Snippet(name: "s", shortcut: ";s", content: "base"))
    try settle([a, b, c])
    try c.edit(";s", "C1"); try c.edit(";s", "C2"); try c.sync()   // C: revision 3
    try b.sync(); try b.edit(";s", "B on C2"); try b.sync()      // B: revision 4, base 3 (C's)
    try a.edit(";s", "A1"); try a.edit(";s", "A2")               // A: revision 3, never pushed
    try a.sync(expectClean: false)                               // pulls B (sorted first) before C, then pushes
    #expect(try a.allTexts().contains("A2"))
    try settle([a, b, c])
    for m in [a, b, c] { #expect(try m.allTexts().contains("B on C2")) }
    #expect(try [a, b, c].contains { try $0.allTexts().contains("A2") })
    #expect(try a.snippet(";s")?.content == "A2" || (try a.store.conflicts()).isEmpty == false)
}

@Test func oneVersusThreeEditsOnThreeDevicesKeepEveryTextAndConvergeAfterResolution() throws {
    for resolution in [SyncConflictResolution.keepLocal, .keepRemote, .keepBoth] {
        for resolver in 0..<3 {
            let m = try macs(3)
            try m[0].store.insert(Snippet(name: "s", shortcut: ";s", content: "base"))
            try settle(m)
            try m[0].edit(";s", "A once")
            for i in 1...3 { try m[1].edit(";s", "B edit \(i)") }
            try settle(m)
            for d in m { #expect(try d.allTexts().isSuperset(of: ["A once", "B edit 3"]), "\(resolution) \(resolver) \(d.name)") }
            // One device resolves; everyone converges on its choice after more rounds.
            try resolveAll(m[resolver], resolution)
            try settle(m)
            let expected = try m[resolver].liveState()
            for d in m { let st = try d.liveState(); #expect(st == expected, "\(resolution) resolved on \(resolver): \(d.name) \(st) vs \(expected)") }
        }
    }
}

@Test func deleteVersusEditKeepsTheEditAndResolvesEitherWay() throws {
    for resolution in [SyncConflictResolution.keepLocal, .keepRemote] {
        let m = try macs(3)
        try m[0].store.insert(Snippet(name: "s", shortcut: ";s", content: "base"))
        try settle(m)
        try m[0].store.delete(id: try #require(try m[0].snippet(";s")).id)
        try m[1].edit(";s", "edited while deleted elsewhere")
        try settle(m)
        for d in m { #expect(try d.allTexts().contains("edited while deleted elsewhere") || d === m[0] && (try d.store.conflicts()).count == 1) }
        #expect(try m[1].snippet(";s")?.content == "edited while deleted elsewhere")
        #expect(try m[0].store.conflicts().count == 1) // the deleting device holds the edit as a conflict
        try resolveAll(m[0], resolution)
        try settle(m)
        let expected = try m[0].liveState()
        for d in m { let st = try d.liveState(); #expect(st == expected, "\(resolution) \(d.name) \(st) vs \(expected)") }
        #expect(try m[0].snippet(";s")?.content == (resolution == .keepRemote ? "edited while deleted elsewhere" : nil))
    }
}

@Test func folderRenameVersusMoveAndFolderDeleteVersusMoveConverge() throws {
    let m = try macs(3)
    let work = try m[0].store.createFolder("Work")
    try m[0].store.insert(Snippet(name: "s", shortcut: ";s", content: "body"))
    try m[0].store.insert(Snippet(name: "t", shortcut: ";t", content: "tbody", folder: "Work"))
    try settle(m)
    try m[0].store.renameFolder(id: work.id, to: "Office")
    try m[1].store.moveSnippets([try #require(try m[1].snippet(";s")).id], toFolder: work.id)
    try settle(m)
    for d in m {
        #expect(try d.snippet(";s")?.folder == "Office" && d.snippet(";t")?.folder == "Office", "\(d.name)")
        #expect(try d.store.conflicts().isEmpty)
    }
    // Delete the folder on one device while another moves a snippet into it: nothing deleted, all unfiled, no orphan id.
    let other = try m[2].store.createFolder("Other")
    try settle(m)
    try m[0].store.deleteFolder(id: work.id)
    try m[2].store.moveSnippets([try #require(try m[2].snippet(";t")).id], toFolder: other.id)
    try settle(m)
    for c in try m.flatMap({ try $0.store.conflicts().map { ($0, $0.kind) } }) { #expect(c.1 == .snippet) }
    try resolveAll(m[1], .keepRemote) // a bystander resolves (it holds one side live, the other as a conflict)
    try settle(m)
    let expected = try m[1].liveState()
    for d in m {
        let st = try d.liveState()
        #expect(st == expected, "\(d.name) \(st) vs \(expected)")
        #expect(try d.store.all().count == 2 && d.store.folders().map(\.name) == ["Other"])
    }
}

@Test func concurrentVariableEditsArePreservedAndConverge() throws {
    let m = try macs(3)
    try m[0].store.setVariable("sig", to: "base")
    try m[0].store.setVariableFlags(name: "sig", synced: true, sensitive: false)
    try settle(m)
    #expect(try m.allSatisfy { try $0.store.variables()["sig"] == "base" })
    try m[1].store.setVariable("sig", to: "from 1")
    try m[2].store.setVariable("sig", to: "from 2")
    try m[2].store.setVariable("sig", to: "from 2 again")
    try settle(m)
    #expect(try m.contains { try $0.allTexts().contains("from 1") } && m.contains { try $0.allTexts().contains("from 2 again") })
    try resolveAll(m[1], .keepRemote)
    try settle(m)
    for d in m { try resolveAll(d, .keepLocal) }
    try settle(m)
    let values = try Set(m.map { try $0.store.variables()["sig"] ?? "-" })
    #expect(values.count == 1, "\(values)")
    // A device-local variable with the same name as a synced one is never overwritten silently.
    let n = try macs(2)
    try n[1].store.setVariable("home", to: "local only")
    try n[0].store.setVariable("home", to: "synced")
    try n[0].store.setVariableFlags(name: "home", synced: true, sensitive: false)
    try settle(n)
    #expect(try n[1].store.variables()["home"] == "local only" && n[1].store.conflicts().count == 1)
}

// MARK: 5. duplicates and replays

@Test func redeliveredCopiedAndConflictedCopyBundlesNeverDuplicate() throws {
    let folder = makeTempFolder()
    let m = try macs(2, folder: folder)
    let (a, b) = (m[0], m[1])
    try a.store.insert(Snippet(name: "one", shortcut: ";one", content: "1"))
    try a.sync()
    try a.store.insert(Snippet(name: "two", shortcut: ";two", content: "2"))
    try a.sync()
    let aBundles = deviceDir(folder, a.store.syncDeviceID).appendingPathComponent("bundles")
    let seqs = try FileManager.default.contentsOfDirectory(atPath: aBundles.path).compactMap { Int64($0.dropLast(5)) }.sorted()
    #expect(seqs.count == 2)
    let first = aBundles.appendingPathComponent("\(seqs[0]).klsb")
    // Provider conflict copies and hidden temp names next to the real files are ignored.
    for name in ["\(seqs[0]) 2.klsb", "\(seqs[0]) (conflicted copy 2026-12-06).klsb", ".\(seqs[1]).klsb.ABC.tmp", "\(seqs[1]).klsb.icloud"] {
        try FileManager.default.copyItem(at: first, to: aBundles.appendingPathComponent(name))
    }
    try b.sync()
    #expect(try b.store.all().count == 2)
    // Re-delivery (peer state lost) and repeated runs: unchanged, no duplicates.
    try resetPeerSequences(b.store)
    let again = try b.sync()
    #expect(again.applied == 0 && again.unchanged == 2 && again.conflicts.isEmpty)
    // An old bundle copied under a newer name, or into another device's folder, is rejected; data is untouched.
    try FileManager.default.copyItem(at: first, to: aBundles.appendingPathComponent("99999.klsb"))
    let bDir = deviceDir(folder, b.store.syncDeviceID).appendingPathComponent("bundles")
    try FileManager.default.createDirectory(at: bDir, withIntermediateDirectories: true)
    try FileManager.default.copyItem(at: first, to: bDir.appendingPathComponent("77777.klsb"))
    let c = try Mac("C", folder: folder, code: a.keys.load()!.recoveryCode)
    let r = try c.sync(expectClean: false)
    #expect(r.issues.contains { if case .sequenceMismatch = $0.error { true } else { false } })
    #expect(r.issues.contains { if case .deviceMismatch = $0.error { true } else { false } })
    #expect(try c.store.all().count == 2 && b.store.all().count == 2)
}

// MARK: 6. deletion propagation

@Test func tombstonesPropagateAndMeetStaleLiveCopiesSafely() throws {
    let m = try macs(3)
    let (a, b, c) = (m[0], m[1], m[2])
    try a.store.insert(Snippet(name: "gone", shortcut: ";gone", content: "delete me"))
    try a.store.insert(Snippet(name: "kept", shortcut: ";kept", content: "base"))
    try settle(m)
    // C goes offline with an untouched copy of ;gone and an edited copy of ;kept.
    try c.edit(";kept", "C offline edit")
    try a.store.delete(id: try #require(try a.snippet(";gone")).id)
    try a.store.delete(id: try #require(try a.snippet(";kept")).id)
    try a.sync(); try b.sync()
    #expect(try b.snippet(";gone") == nil && b.snippet(";kept") == nil)
    try settle(m)
    #expect(try c.snippet(";gone") == nil)                         // untouched stale copy: deletion applies
    #expect(try c.snippet(";kept")?.content == "C offline edit")   // edited stale copy: kept, conflict recorded
    #expect(try c.store.conflicts().count == 1)
    #expect(try m.contains { try $0.allTexts().contains("C offline edit") })
    // A re-created snippet with the deleted shortcut doesn't collide with the tombstone.
    try b.store.insert(Snippet(name: "gone", shortcut: ";gone", content: "new life"))
    try settle(m)
    #expect(try m.allSatisfy { try $0.snippet(";gone")?.content == "new life" })

    // Folder deletion with snippets: snippets survive, unfiled, on every device.
    let f = try a.store.createFolder("Doomed")
    try a.store.insert(Snippet(name: "in", shortcut: ";in", content: "inside", folder: "Doomed"))
    try settle(m)
    try a.store.deleteFolder(id: f.id)
    try settle(m)
    for d in m {
        #expect(try d.snippet(";in")?.content == "inside" && d.snippet(";in")?.folder == nil, "\(d.name)")
        #expect(try !d.store.folders().contains { $0.name == "Doomed" })
    }
}

// MARK: 7. interrupted sync

/// Wraps a transport and fails chosen operations a set number of times.
final class FlakyTransport: SyncTransport {
    let inner: SyncTransport
    var failWriteBundle = 0, failWriteManifest = 0, failReadBundle = 0
    init(_ inner: SyncTransport) { self.inner = inner }
    struct Boom: Error {}
    func deviceIDs() throws -> [String] { try inner.deviceIDs() }
    func readManifest(deviceID: String) throws -> Data? { try inner.readManifest(deviceID: deviceID) }
    func writeManifest(_ data: Data, deviceID: String) throws {
        if failWriteManifest > 0 { failWriteManifest -= 1; throw SyncError.transport("simulated crash") }
        try inner.writeManifest(data, deviceID: deviceID)
    }
    func bundleSequences(deviceID: String) throws -> [Int64] { try inner.bundleSequences(deviceID: deviceID) }
    func readBundle(deviceID: String, sequence: Int64) throws -> Data? {
        if failReadBundle > 0 { failReadBundle -= 1; throw SyncError.transport("simulated read failure") }
        return try inner.readBundle(deviceID: deviceID, sequence: sequence)
    }
    func writeBundle(_ data: Data, deviceID: String, sequence: Int64) throws {
        if failWriteBundle > 0 { failWriteBundle -= 1; throw SyncError.transport("simulated crash") }
        try inner.writeBundle(data, deviceID: deviceID, sequence: sequence)
    }
    func startWatching(onChange: @escaping () -> Void) throws {}
    func stopWatching() {}
}

/// Forwards to a store but "crashes" (throws) at a chosen step, as if the process died there.
final class CrashingDatabase: SyncDatabase {
    let inner: SnippetStore
    var crashOnUpsertPeer = 0, crashOnMarkSynced = 0
    init(_ inner: SnippetStore) { self.inner = inner }
    struct Crash: Error {}
    var syncDeviceID: String { inner.syncDeviceID }
    func localChanges(after sequence: Int64, limit: Int) throws -> [(sequence: Int64, record: SyncRecord)] {
        try inner.localChanges(after: sequence, limit: limit)
    }
    func latestLocalSequence() throws -> Int64 { try inner.latestLocalSequence() }
    func applyRemote(_ record: SyncRecord) throws -> SyncApplyResult { try inner.applyRemote(record) }
    func markSynced(_ record: SyncRecord) throws {
        if crashOnMarkSynced > 0 { crashOnMarkSynced -= 1; throw Crash() }
        try inner.markSynced(record)
    }
    func conflicts() throws -> [SyncConflict] { try inner.conflicts() }
    func resolveConflict(_ id: UUID, resolution: SyncConflictResolution) throws { try inner.resolveConflict(id, resolution: resolution) }
    func peers() throws -> [SyncPeer] { try inner.peers() }
    func upsertPeer(_ peer: SyncPeer) throws {
        if crashOnUpsertPeer > 0, peer.lastSequence > 0 { crashOnUpsertPeer -= 1; throw Crash() }
        try inner.upsertPeer(peer)
    }
    func removePeer(_ deviceID: String) throws { try inner.removePeer(deviceID) }
}

@Test func interruptedRunsRecoverWithoutDuplicatesOrLosses() throws {
    let folder = makeTempFolder()
    let m = try macs(2, folder: folder)
    let (a, b) = (m[0], m[1])
    for i in 0..<5 { try a.store.insert(Snippet(name: "n\(i)", shortcut: ";s\(i)", content: "v\(i)")) }

    // Push crashes: before the bundle exists, then after the bundle but before the manifest.
    let flaky = FlakyTransport(FolderTransport(url: folder))
    a.use(flaky)
    flaky.failWriteBundle = 1
    #expect(try a.sync(expectClean: false).pushedBundles == 0)
    flaky.failWriteManifest = 1
    #expect(try a.sync(expectClean: false).pushedBundles == 1)
    #expect(try a.sync().pushedBundles == 1) // same range re-exported (manifest missing), file overwritten
    // A leftover temp file from a killed writer is ignored.
    try Data("partial".utf8).write(to: deviceDir(folder, a.store.syncDeviceID).appendingPathComponent("bundles/.5.klsb.DEAD.tmp"))

    // Pull crashes between applying records and saving the peer's sequence (and before markSynced).
    let crashing = CrashingDatabase(b.store)
    b.use(FolderTransport(url: folder), store: crashing)
    crashing.crashOnUpsertPeer = 1
    #expect(try b.sync(expectClean: false).issues.count == 1) // reported for that peer; its sequence not saved
    #expect(try b.store.peers().first?.lastSequence ?? 0 == 0)
    #expect(try b.store.all().count == 5)
    crashing.crashOnMarkSynced = 1
    b.use(FolderTransport(url: folder), store: crashing)
    #expect(try b.sync(expectClean: false).issues.count == 1)
    let rerun = try b.sync()
    #expect(rerun.conflicts.isEmpty && rerun.applied == 0)
    #expect(try b.store.all().count == 5 && b.store.conflicts().isEmpty)

    // A transient read failure stops that peer for the run only.
    try a.edit(";s0", "edited")
    try a.sync()
    let bFlaky = FlakyTransport(FolderTransport(url: folder))
    b.use(bFlaky)
    bFlaky.failReadBundle = 1
    #expect(try b.sync(expectClean: false).applied == 0)
    #expect(try b.sync().applied == 1 && b.snippet(";s0")?.content == "edited")
}

@Test func manifestWrittenButBundleLostIsRepairedByTheAuthor() throws {
    // Regression (P1): if the author's newest bundle disappears from the folder (provider loss, user cleanup) while its
    // manifest stays, peers waited at a gap forever because the author never re-exported.
    let folder = makeTempFolder()
    let m = try macs(2, folder: folder)
    let (a, b) = (m[0], m[1])
    try a.store.insert(Snippet(name: "one", shortcut: ";one", content: "1"))
    try a.sync(); try b.sync()
    try a.store.insert(Snippet(name: "two", shortcut: ";two", content: "2"))
    try a.sync()
    let bundles = deviceDir(folder, a.store.syncDeviceID).appendingPathComponent("bundles")
    let newest = try FileManager.default.contentsOfDirectory(atPath: bundles.path).compactMap { Int64($0.dropLast(5)) }.max()!
    try FileManager.default.removeItem(at: bundles.appendingPathComponent("\(newest).klsb"))
    #expect(try b.sync().applied == 0)
    try a.sync(expectClean: false)
    try b.sync()
    #expect(try b.snippet(";two")?.content == "2" && b.store.all().count == 2)
}

// MARK: 11. counters never travel

@Test func countersNeverLeaveTheDevice() throws {
    let folder = makeTempFolder()
    let m = try macs(2, folder: folder)
    try m[0].store.insert(Snippet(name: "inv", shortcut: ";inv", content: "#{counter:invoice}", isTemplate: true))
    try m[0].store.setCounter("invoice", to: 41)
    try m[0].store.beginTransaction(); _ = try m[0].store.reserveCounter("invoice"); try m[0].store.commit()
    try settle(m)
    #expect(try m[1].store.counterValue("invoice") == 0 && m[0].store.counterValue("invoice") == 42)
    let keyring = try #require(try m[0].keys.load())
    let dir = deviceDir(folder, m[0].store.syncDeviceID).appendingPathComponent("bundles")
    for name in try FileManager.default.contentsOfDirectory(atPath: dir.path) {
        let (_, records) = try SyncBundle.decode(try Data(contentsOf: dir.appendingPathComponent(name)), keyring: keyring)
        #expect(!records.isEmpty)
        for r in records {
            let json = String(decoding: r.payload ?? Data(), as: UTF8.self)
            #expect(!json.contains("\"value\":42") && !json.contains("\"value\":41"))
            #expect([.snippet, .folder, .variable].contains(r.kind))
        }
    }
}

// MARK: 12. parallel writers including sync applies

@Test func parallelWritersAndSyncAppliesKeepTheDatabaseConsistent() throws {
    let url = makeTempFolder().appendingPathComponent("keyloom.sqlite3")
    let setup = try SnippetStore(url: url)
    try setup.insert(Snippet(name: "shared", shortcut: ";shared", content: "0"))
    let sharedID = try #require(try setup.find(";shared")).id
    let peerSnippets = (0..<40).map { Snippet(name: "p\($0)", shortcut: ";p\($0)z", content: "remote \($0)") }
    let enc = JSONEncoder(); enc.dateEncodingStrategy = .millisecondsSince1970
    let remoteRecords = try peerSnippets.map { s in
        SyncRecord(kind: .snippet, id: s.id.uuidString, revision: 1, modifiedAt: Date(), deviceID: "peerdevice", deleted: false,
                   payload: try enc.encode(s))
    }
    let tally = OSAllocatedUnfairLock(initialState: (updates: 0, conflicts: 0, failures: [String]()))
    DispatchQueue.concurrentPerform(iterations: 8) { worker in
        do {
            let store = try SnippetStore(url: url, checkIntegrity: false)
            for i in 0..<25 {
                switch worker % 4 {
                case 0: try store.insert(Snippet(name: "w", shortcut: ";w\(worker)-\(i)z", content: "x"))
                case 1: try store.createFolder("F\(worker)-\(i)")
                case 2: try store.setVariable("v\(worker)x\(i % 5)", to: "\(i)")
                default:
                    for r in remoteRecords where Int(r.id.utf8.first!) % 4 == i % 4 { _ = try store.applyRemote(r) }
                }
                // Everyone also races on one snippet with optimistic concurrency.
                var s = try #require(try store.find(";shared"))
                s.content = "\(worker)-\(i)"
                do { try store.update(s); tally.withLock { $0.updates += 1 } } catch StoreError.conflict { tally.withLock { $0.conflicts += 1 } }
            }
        } catch { tally.withLock { $0.failures.append("\(worker): \(error)") } }
    }
    let (updates, conflicts, failures) = tally.withLock { ($0.updates, $0.conflicts, $0.failures) }
    #expect(failures.isEmpty, "\(failures)")
    let store = try SnippetStore(url: url)
    var db: OpaquePointer?
    sqlite3_open_v2(url.path, &db, SQLITE_OPEN_READONLY, nil)
    var st: OpaquePointer?
    sqlite3_prepare_v2(db, "PRAGMA integrity_check", -1, &st, nil)
    #expect(sqlite3_step(st) == SQLITE_ROW && String(cString: sqlite3_column_text(st, 0)) == "ok")
    sqlite3_finalize(st); sqlite3_close(db)
    #expect(try store.find(sharedID.uuidString)?.revision == 1 + updates) // every successful update counted once
    #expect(updates + conflicts == 200 && updates > 0)
    #expect(try store.all().count == 1 + 2 * 25 + 40)
    #expect(try store.folders().count == 2 * 25)
    #expect(try store.variables().count == 2 * 5)
}

// MARK: known limitation (P2)

@Test func sameNamedFoldersCreatedBeforePairingLoseNoSnippets() throws {
    // Two libraries that each had a "Work" folder (different ids) before pairing: the second folder is held as a
    // conflict and its snippets arrive unfiled on the other Mac. Current behaviour, not silent loss: every snippet exists
    // on both devices.
    let m = try macs(2)
    try m[0].store.insert(Snippet(name: "a", shortcut: ";a", content: "from 0", folder: "Work"))
    try m[1].store.insert(Snippet(name: "b", shortcut: ";b", content: "from 1", folder: "Work"))
    try settle(m)
    for d in m {
        #expect(try Set(d.store.all().map(\.content)) == ["from 0", "from 1"])
        #expect(try d.store.folders().map(\.name) == ["Work"])
        #expect(try d.store.conflicts().map(\.kind) == [.folder])
    }
}

/// The journal sends each record at its last change, so a folder renamed after a snippet was filed in it comes after the
/// snippet in the first bundle. The receiver applies folders first, or the snippet lands unfiled (and that echoes back).
@Test func snippetFiledInAFolderRenamedBeforeTheFirstSyncKeepsItsFolder() throws {
    let m = try macs(2)
    let work = try m[0].store.createFolder("Work")
    try m[0].store.insert(Snippet(name: "t", shortcut: ";t", content: "body", folder: "Work"))
    try m[0].store.renameFolder(id: work.id, to: "Office")
    try m[0].sync(); try m[1].sync()
    #expect(try m[1].snippet(";t")?.folder == "Office")
}
