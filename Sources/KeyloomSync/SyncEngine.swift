import Foundation
import KeyloomStorage

/// What the engine needs from the database. `SnippetStore` conforms (KeyloomStorage owns the semantics: change journal,
/// last-writer-wins by revision, conflict when both sides changed since the last sync).
public protocol SyncDatabase {
    var syncDeviceID: String { get }
    func localChanges(after sequence: Int64, limit: Int) throws -> [(sequence: Int64, record: SyncRecord)]
    func latestLocalSequence() throws -> Int64
    func applyRemote(_ record: SyncRecord) throws -> SyncApplyResult
    func markSynced(_ record: SyncRecord) throws
    func conflicts() throws -> [SyncConflict]
    func resolveConflict(_ id: UUID, resolution: SyncConflictResolution) throws
    func peers() throws -> [SyncPeer]
    func upsertPeer(_ peer: SyncPeer) throws
    func removePeer(_ deviceID: String) throws
}

public struct SyncIssue: Equatable, Sendable {
    public var deviceID: String?
    public var error: SyncError
}

public struct SyncRunResult: Equatable, Sendable {
    public var pushedBundles = 0
    public var pushedRecords = 0
    public var applied = 0
    public var unchanged = 0
    public var ignored = 0
    public var conflicts: [UUID] = []
    public var issues: [SyncIssue] = []
    /// A per-run budget was exhausted: run again.
    public var hasMore = false
}

public struct SyncStatus: Equatable, Sendable {
    public var lastAttempt: Date?
    public var lastSuccess: Date?
    public var lastError: SyncError?
    public var pendingConflicts = 0
}

/// One `syncOnce()` = pull every peer's new bundles, then push local changes. Not reentrant (serialised by a lock);
/// the app calls it from one background queue, on watcher events, at launch and on "Sync Now". The agent never syncs.
public final class SyncEngine {
    public let store: SyncDatabase
    public let transport: SyncTransport
    public let keys: SyncKeyStore
    public let deviceName: String
    public let limits: SyncLimits
    private let now: () -> Date
    private let lock = NSLock()
    public private(set) var status = SyncStatus()

    public init(store: SyncDatabase, transport: SyncTransport, keys: SyncKeyStore, deviceName: String = "Mac",
                limits: SyncLimits = SyncLimits(), now: @escaping () -> Date = Date.init) {
        self.store = store; self.transport = transport; self.keys = keys
        self.deviceName = String(deviceName.prefix(128)); self.limits = limits; self.now = now
    }

    /// Throws only when sync can't start (no key, invalid device id, keychain or database unavailable). Per-peer and
    /// per-file problems are collected in `issues`; state only advances after a bundle was fully applied.
    @discardableResult
    public func syncOnce() throws -> SyncRunResult {
        lock.lock(); defer { lock.unlock() }
        var result = SyncRunResult()
        do {
            try run(&result)
        } catch {
            let e = wrap(error)
            status.lastAttempt = now(); status.lastError = e
            throw e
        }
        status.lastAttempt = now()
        status.lastError = result.issues.first?.error
        if result.issues.isEmpty { status.lastSuccess = status.lastAttempt }
        status.pendingConflicts = (try? store.conflicts().count) ?? status.pendingConflicts
        return result
    }

    /// New key epoch, published in the key file when there is one. Returns its recovery code (internal; tests).
    @discardableResult
    public func rotateKey() throws -> String {
        lock.lock(); defer { lock.unlock() }
        guard let keyring = try keys.load() else { throw SyncError.noKeys }
        let rotated = keyring.rotated()
        try keys.save(rotated)
        // A failed upload isn't an error here: the next run's reconcileKeyFile publishes it.
        if let storage = transport as? SyncKeyFileStorage, let key = rotated.password {
            try? storage.writeKeyFile(SyncPassword.seal(code: rotated.recoveryCode, with: key))
        }
        return rotated.recoveryCode
    }

    /// Before each run: picks up a key another device replaced (same password), or restores a missing key file.
    /// A key file this device can't open means the password changed elsewhere.
    func reconcileKeyFile() throws {
        guard let storage = transport as? SyncKeyFileStorage else { return }
        guard let local = try keys.load() else { throw SyncError.noKeys }
        let stored = try storage.readKeyFile()
        guard let key = local.password else {
            if stored != nil { throw SyncError.passwordRequired } // the group got a password after this device joined
            return // a group from before sync passwords
        }
        guard let stored else { return try storage.writeKeyFile(SyncPassword.seal(code: local.recoveryCode, with: key)) }
        guard let code = try SyncPassword.open(stored, key: key) else { throw SyncError.passwordRequired }
        let merged = try local.adopting(recoveryCode: code) // never downgrades
        if merged != local { try keys.save(merged) }
        if merged.recoveryCode != code { try storage.writeKeyFile(SyncPassword.seal(code: merged.recoveryCode, with: key)) }
    }

    /// Device removal = mark the peer removed (its folder is ignored from now on) + rotate, so it can't read new bundles.
    @discardableResult
    public func removeDevice(_ deviceID: String) throws -> String {
        try {
            lock.lock(); defer { lock.unlock() }
            let existing = try store.peers().first { $0.deviceID == deviceID }
            var peer = existing ?? SyncPeer(deviceID: deviceID, name: deviceID, lastSequence: 0, lastSeen: nil, removed: true)
            peer.removed = true
            try store.upsertPeer(peer)
        }()
        return try rotateKey()
    }

    // MARK: Run

    private func run(_ result: inout SyncRunResult) throws {
        try reconcileKeyFile()
        guard var keyring = try keys.load() else { throw SyncError.noKeys }
        let me = store.syncDeviceID
        guard isValidSyncDeviceID(me) else { throw SyncError.invalidDeviceID(me) }
        try pull(me: me, keyring: &keyring, result: &result)
        try push(me: me, keyring: keyring, result: &result)
    }

    private func pull(me: String, keyring: inout SyncKeyring, result: inout SyncRunResult) throws {
        let known = Dictionary(try store.peers().map { ($0.deviceID, $0) }, uniquingKeysWith: { a, _ in a })
        var budget = limits.maxBundlesPulledPerRun
        let devices: [String]
        do { devices = try transport.deviceIDs().sorted() } catch { result.issues.append(SyncIssue(deviceID: nil, error: wrap(error))); return }

        for id in devices where id != me && known[id]?.removed != true {
            var peer = known[id] ?? SyncPeer(deviceID: id, name: id, lastSequence: 0, lastSeen: nil, removed: false)
            var dirty = known[id] == nil
            do {
                if let data = try transport.readManifest(deviceID: id) {
                    let (keyID, manifest) = try SyncManifest.open(data, deviceID: id, keyring: keyring, limits: limits)
                    if keyID == keyring.currentKeyID, keyring.mergeRetired(manifest.retiredKeys) { try keys.save(keyring) }
                    // Caught up with a manifest sealed with a newer epoch: everything the peer writes from now on uses it.
                    if keyID > peer.keyEpoch, manifest.latestSequence <= peer.lastSequence { peer.keyEpoch = keyID; dirty = true }
                    if manifest.latestSequence < peer.lastSequence {
                        result.issues.append(SyncIssue(deviceID: id, error: .manifestRollback(
                            deviceID: id, manifest: manifest.latestSequence, lastApplied: peer.lastSequence)))
                    } else if manifest.name != peer.name {
                        peer.name = String(manifest.name.prefix(128)); dirty = true
                    }
                } else if known[id] == nil {
                    continue // adopt a new device only once its authenticated manifest exists
                }
            } catch {
                result.issues.append(SyncIssue(deviceID: id, error: wrap(error)))
                if known[id] == nil { continue }
            }
            if dirty { try store.upsertPeer(peer) }

            let sequences: [Int64]
            do { sequences = try transport.bundleSequences(deviceID: id).filter { $0 > peer.lastSequence }.sorted() } catch {
                result.issues.append(SyncIssue(deviceID: id, error: wrap(error))); continue
            }
            for seq in sequences {
                guard budget > 0 else { result.hasMore = true; break }
                budget -= 1
                do {
                    guard let data = try transport.readBundle(deviceID: id, sequence: seq) else { break }
                    try apply(data, peer: &peer, fileSequence: seq, keyring: keyring, result: &result)
                } catch {
                    result.issues.append(SyncIssue(deviceID: id, error: wrap(error)))
                    break // retry this peer from the same point next run
                }
            }
        }
    }

    private func apply(_ data: Data, peer: inout SyncPeer, fileSequence: Int64, keyring: SyncKeyring,
                       result: inout SyncRunResult) throws {
        let (header, records) = try SyncBundle.decode(data, keyring: keyring, limits: limits)
        guard header.deviceID == peer.deviceID else { throw SyncError.deviceMismatch(expected: peer.deviceID, found: header.deviceID) }
        guard header.sequence == fileSequence else { throw SyncError.sequenceMismatch(expected: fileSequence, found: header.sequence) }
        guard header.sequence > peer.lastSequence else {
            throw SyncError.replay(deviceID: peer.deviceID, sequence: header.sequence, lastApplied: peer.lastSequence)
        }
        // Overlap (previous < lastSequence) is fine: re-applied records come back `.unchanged`.
        guard header.previous <= peer.lastSequence else {
            throw SyncError.gap(deviceID: peer.deviceID, lastApplied: peer.lastSequence, bundlePrevious: header.previous)
        }
        // Devices never downgrade their key, so a later bundle under an older epoch was forged by a removed Mac.
        guard header.keyID >= peer.keyEpoch else {
            throw SyncError.retiredKey(deviceID: peer.deviceID, keyID: header.keyID, peerEpoch: peer.keyEpoch)
        }
        var synced: [SyncRecord] = []
        // Folders first: a snippet filed in a folder created in the same bundle must find it (else it lands unfiled).
        for record in records.filter({ $0.kind == .folder }) + records.filter({ $0.kind != .folder }) {
            switch try store.applyRemote(record) {
            case .applied: result.applied += 1; synced.append(record)
            case .unchanged: result.unchanged += 1; synced.append(record)
            case .olderIgnored: result.ignored += 1
            case .conflict(let id): result.conflicts.append(id)
            }
        }
        for record in synced { try store.markSynced(record) }
        peer.lastSequence = header.sequence
        peer.keyEpoch = max(peer.keyEpoch, header.keyID)
        peer.lastSeen = now()
        try store.upsertPeer(peer)
    }

    private func push(me: String, keyring: SyncKeyring, result: inout SyncRunResult) throws {
        var exported: Int64 = 0
        var manifestCurrent = false
        do {
            if let data = try transport.readManifest(deviceID: me) {
                let (keyID, manifest) = try SyncManifest.open(data, deviceID: me, keyring: keyring, limits: limits)
                exported = manifest.latestSequence
                manifestCurrent = keyID == keyring.currentKeyID && manifest.name == deviceName
                    && manifest.retiredKeys == keyring.retiredEpochs
            }
        } catch {
            // Unreadable own manifest (other group, tampering, wiped folder): re-export everything. Peers skip what they have.
            result.issues.append(SyncIssue(deviceID: me, error: wrap(error)))
        }
        if exported > (try store.latestLocalSequence()) { exported = 0 } // folder from another database: start over
        // Our newest bundle vanished (provider loss, manual cleanup): peers would wait at a gap forever. Re-export.
        if exported > 0, let mine = try? transport.bundleSequences(deviceID: me), !mine.contains(exported) { exported = 0 }

        var limit = limits.maxRecordsPerBundle
        while result.pushedBundles < limits.maxBundlesPushedPerRun {
            let changes = try store.localChanges(after: exported, limit: limit)
            guard let last = changes.last else { break }
            let data: Data
            do {
                data = try SyncBundle.encode(records: changes.map(\.record), deviceID: me, sequence: last.sequence,
                                             previous: exported, createdAt: now(), keyring: keyring, limits: limits)
            } catch SyncError.oversize where changes.count > 1 {
                limit = max(1, changes.count / 2); continue
            }
            do { try transport.writeBundle(data, deviceID: me, sequence: last.sequence) } catch {
                result.issues.append(SyncIssue(deviceID: me, error: wrap(error))); break
            }
            for change in changes { try store.markSynced(change.record) }
            exported = last.sequence
            result.pushedBundles += 1; result.pushedRecords += changes.count
            manifestCurrent = false
            limit = limits.maxRecordsPerBundle
        }
        if result.pushedBundles == limits.maxBundlesPushedPerRun, !(try store.localChanges(after: exported, limit: 1)).isEmpty {
            result.hasMore = true
        }
        guard !manifestCurrent else { return } // no write when nothing changed: other devices' watchers stay quiet
        let manifest = SyncManifest(deviceID: me, name: deviceName, latestSequence: exported, retiredKeys: keyring.retiredEpochs)
        do { try transport.writeManifest(try manifest.seal(keyring: keyring, createdAt: now(), limits: limits), deviceID: me) } catch {
            result.issues.append(SyncIssue(deviceID: me, error: wrap(error)))
        }
    }

    private func wrap(_ error: Error) -> SyncError {
        (error as? SyncError) ?? .database(String(describing: type(of: error)) + ": " + error.localizedDescription)
    }
}
