import Foundation
import KeyloomStorage
@testable import KeyloomSync

/// In-memory stand-in for SnippetStore's sync APIs: journal of local edits (remote applies aren't journaled),
/// last-writer-wins by revision, conflict when both sides changed since the last sync.
final class FakeDatabase: SyncDatabase {
    let syncDeviceID: String
    private(set) var records: [String: SyncRecord] = [:]
    private var synced: [String: Int] = [:]
    private var journal: [(seq: Int64, key: String)] = []
    private var seq: Int64 = 0
    private var conflictRows: [SyncConflict] = []
    private var peerRows: [String: SyncPeer] = [:]

    init(_ deviceID: String) { syncDeviceID = deviceID }

    private func key(_ kind: SyncRecordKind, _ id: String) -> String { "\(kind.rawValue)/\(id)" }

    func edit(_ id: String, _ text: String, kind: SyncRecordKind = .snippet) {
        let k = key(kind, id)
        records[k] = SyncRecord(kind: kind, id: id, revision: (records[k]?.revision ?? 0) + 1, modifiedAt: Date(),
                                deviceID: syncDeviceID, deleted: false, payload: Data(text.utf8))
        seq += 1; journal.append((seq, k))
    }

    func delete(_ id: String, kind: SyncRecordKind = .snippet) {
        let k = key(kind, id)
        records[k] = SyncRecord(kind: kind, id: id, revision: (records[k]?.revision ?? 0) + 1, modifiedAt: Date(),
                                deviceID: syncDeviceID, deleted: true, payload: nil)
        seq += 1; journal.append((seq, k))
    }

    func text(_ id: String, kind: SyncRecordKind = .snippet) -> String? {
        guard let r = records[key(kind, id)], !r.deleted, let p = r.payload else { return nil }
        return String(decoding: p, as: UTF8.self)
    }

    func localChanges(after sequence: Int64, limit: Int) throws -> [(sequence: Int64, record: SyncRecord)] {
        // Latest entry per record, like SnippetStore (GROUP BY record, MAX(seq)).
        var latest: [String: Int64] = [:]
        for e in journal where e.seq > sequence { latest[e.key] = e.seq }
        return latest.map { (seq: $0.value, key: $0.key) }.sorted { $0.seq < $1.seq }.prefix(limit).map { entry in
            var r = records[entry.key]!
            r.baseRevision = synced[entry.key]
            return (entry.seq, r)
        }
    }

    func latestLocalSequence() throws -> Int64 { seq }

    /// Mirrors SnippetStore+Sync.swift (L = local revision, S = synced revision): a newer remote applies only when its
    /// author saw our version or a later one (baseRevision >= L when unchanged, == L when changed), else conflict.
    func applyRemote(_ r: SyncRecord) throws -> SyncApplyResult {
        let k = key(r.kind, r.id)
        guard let l = records[k] else { records[k] = r; synced[k] = r.revision; return .applied }
        if l.deleted == r.deleted, l.payload == r.payload {
            if r.revision > l.revision { records[k]?.revision = r.revision }
            synced[k] = max(l.revision, r.revision)
            return .unchanged
        }
        let s = synced[k]
        if s == l.revision {
            if r.revision < l.revision { return .olderIgnored }
            if r.revision == l.revision { return conflict(l, r) }
            guard let base = r.baseRevision, base >= l.revision else { return conflict(l, r) }
        } else if !(r.baseRevision == l.revision && r.revision > l.revision) {
            if let s, r.revision <= s { return .olderIgnored }
            return conflict(l, r)
        }
        records[k] = r
        synced[k] = r.revision
        return .applied
    }

    private func conflict(_ l: SyncRecord, _ r: SyncRecord) -> SyncApplyResult {
        if let existing = conflictRows.first(where: { $0.remote == r }) { return .conflict(existing.id) }
        let c = SyncConflict(id: UUID(), kind: r.kind, recordID: r.id, local: l, remote: r, detectedAt: Date())
        conflictRows.append(c)
        return .conflict(c.id)
    }

    func markSynced(_ r: SyncRecord) throws { synced[key(r.kind, r.id)] = max(synced[key(r.kind, r.id)] ?? 0, r.revision) }
    func conflicts() throws -> [SyncConflict] { conflictRows }
    func resolveConflict(_ id: UUID, resolution: SyncConflictResolution) throws { conflictRows.removeAll { $0.id == id } }
    func peers() throws -> [SyncPeer] { Array(peerRows.values) }
    func upsertPeer(_ peer: SyncPeer) throws { peerRows[peer.deviceID] = peer }
    func removePeer(_ deviceID: String) throws { peerRows[deviceID] = nil }
}

struct Device {
    let db: FakeDatabase
    let keys: InMemoryKeyStore
    let transport: FolderTransport
    let engine: SyncEngine

    init(_ id: String, folder: URL, keyring: SyncKeyring, limits: SyncLimits = SyncLimits()) {
        db = FakeDatabase(id)
        keys = InMemoryKeyStore(keyring)
        transport = FolderTransport(url: folder)
        engine = SyncEngine(store: db, transport: transport, keys: keys, deviceName: "Mac \(id)", limits: limits)
    }

    func peer(_ id: String) -> SyncPeer? { try! db.peers().first { $0.deviceID == id } }
}

func makeTempFolder() -> URL {
    let url = FileManager.default.temporaryDirectory.appendingPathComponent("keyloom-sync-tests-\(UUID().uuidString)", isDirectory: true)
    try! FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
    return url
}

func deviceDir(_ folder: URL, _ id: String) -> URL {
    folder.appendingPathComponent("keyloom-sync/v1/devices/\(id)", isDirectory: true)
}

func flipByte(_ data: Data, at index: Int) -> Data {
    var d = Data(data)
    d[index] ^= 0x01
    return d
}
