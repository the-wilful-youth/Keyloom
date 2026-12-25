import CommonCrypto
import Foundation
import KeyloomCore
import KeyloomTemplates
import SQLite3

// Sync record APIs (schema v3). Rules, per record (kind + id); L = local revision, S = local synced revision:
// - Every local change bumps the record's revision and is journaled in `sync_log` by triggers. Changes applied from
//   peers are not journaled (no echo); `localChanges` sends each record's current state with `baseRevision = S`.
// - S is the local revision last known to match the peers: set by `markSynced` after an export (never moves
//   backwards) and by `applyRemote`/`resolveConflict`.
// - applyRemote, in order:
//   1. same content hash -> unchanged (L raised to the remote revision if lower, silently; S = max(L, remote)).
//   2. no local record -> applied.
//   3. L == S (unchanged since sync): remote revision < L -> olderIgnored; remote revision > L and baseRevision >= L
//      (author saw our version or a later one) -> applied; otherwise (same revision, base < L, nil base) -> conflict.
//   4. L != S (changed since sync): remote.baseRevision == L (author saw our version) -> applied; remote revision <= S ->
//      olderIgnored; anything else, including nil baseRevision from old clients -> conflict (local kept, remote stored).
//   A snippet/folder that would break shortcut or folder-name rules becomes a conflict, never an overwrite.
//   Tombstones follow the same rules. Conflicts are deduplicated by (remote revision, content hash).

extension SnippetStore {
    /// This database's sync identity (`meta.device_id`).
    public var syncDeviceID: String { deviceID }

    public func syncDeviceName() throws -> String? { try scalarText("SELECT value FROM meta WHERE key = 'sync_device_name'") }

    public func setSyncDeviceName(_ name: String) throws {
        let trimmed = String(name.trimmingCharacters(in: .whitespacesAndNewlines).prefix(SnippetRules.maxNameLength))
        try transaction {
            try run("INSERT INTO meta (key, value) VALUES ('sync_device_name', ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value", [.text(trimmed)])
        }
    }

    // MARK: outgoing

    public func latestLocalSequence() throws -> Int64 { try scalarInt("SELECT COALESCE(MAX(seq), 0) FROM sync_log") ?? 0 }

    /// Local changes journaled after `sequence`, one entry per record (its current state), in journal order.
    /// Pass the last returned sequence as the next `after`. Records no longer syncable (a variable whose sync was
    /// turned off) are skipped, in SQL so they don't use up `limit` (a batch of only skipped rows would stall the push).
    public func localChanges(after sequence: Int64, limit: Int = 500) throws -> [(sequence: Int64, record: SyncRecord)] {
        let rows = try query("""
            SELECT kind, record_id, MAX(seq) AS last FROM sync_log WHERE seq > ?
              AND NOT (kind = 'variable' AND record_id IN (SELECT name FROM variables WHERE synced = 0 OR sensitive = 1))
            GROUP BY kind, record_id ORDER BY last LIMIT ?
            """, [.int(sequence), .int(Int64(max(1, limit)))]) { (Self.text($0, 0), Self.text($0, 1), sqlite3_column_int64($0, 2)) }
        var out: [(sequence: Int64, record: SyncRecord)] = []
        for (kind, id, seq) in rows {
            guard let k = SyncRecordKind(rawValue: kind), var record = try localRecord(k, id, syncableOnly: true) else { continue }
            if let base = try syncState(k, id) { record.baseRevision = base.revision; record.baseHash = base.hash }
            out.append((seq, record))
        }
        return out
    }

    /// Records that `record` (as exported or applied) now matches the peers. Never moves the synced revision backwards,
    /// so marking an older re-delivered record can't make an unchanged local copy look edited.
    public func markSynced(_ record: SyncRecord) throws {
        let hash = try Self.contentHash(record)
        try transaction {
            try run("""
                INSERT INTO sync_state (kind, record_id, synced_revision, synced_hash) VALUES (?, ?, ?, ?)
                ON CONFLICT(kind, record_id) DO UPDATE SET synced_revision = excluded.synced_revision, synced_hash = excluded.synced_hash
                WHERE excluded.synced_revision > synced_revision
                """, [.text(record.kind.rawValue), .text(record.id), .int(Int64(record.revision)), .text(hash)])
        }
    }

    // MARK: incoming

    public func applyRemote(_ remote: SyncRecord) throws -> SyncApplyResult {
        let remote = try Self.normalized(remote)
        let remoteHash = try Self.contentHash(remote)
        return try transaction {
            let local = try localRecord(remote.kind, remote.id, syncableOnly: false)
            if let local {
                if try Self.contentHash(local) == remoteHash {
                    if remote.revision > local.revision {
                        try applyingGuard { try setRevision(remote.kind, remote.id, remote.revision, bump: false) }
                    }
                    try setSyncState(remote.kind, remote.id, revision: max(local.revision, remote.revision), hash: remoteHash)
                    return .unchanged
                }
                let state = try syncState(remote.kind, remote.id)
                let synced = state?.revision
                // `base == L` means "the author saw our version" only if the content matches as well: revision numbers
                // collide across devices (P0 regression: unpushed local edits were overwritten by a colliding revision).
                // Unchanged since sync: compare with what we agreed on; changed: with the current local content.
                // Both are comma-separated lists after a resolution acknowledged both sides of a fork (I-6).
                let expected = synced == local.revision ? state.map { $0.hash.split(separator: ",") } ?? []
                    : [Substring(try Self.contentHash(local))]
                let sawOurs = remote.baseHash.map { $0.split(separator: ",").contains(where: expected.contains) } ?? true
                if synced == local.revision {
                    if remote.revision < local.revision { return .olderIgnored }
                    // Newer, but only safe if its author had seen our version (or a later one): a base below L or
                    // missing means a concurrent edit from another device, which must not silently replace ours.
                    guard remote.revision > local.revision, let base = remote.baseRevision, base > local.revision || base == local.revision && sawOurs else {
                        return try recordConflict(local: local, remote: remote, hash: remoteHash)
                    }
                } else if !(remote.baseRevision == local.revision && remote.revision > local.revision && sawOurs) {
                    // Local changed since sync: apply only a record built on our current version.
                    if let synced, remote.revision <= synced { return .olderIgnored }
                    return try recordConflict(local: local, remote: remote, hash: remoteHash)
                }
            }
            if try clashProblem(remote) != nil {
                return try recordConflict(local: local, remote: remote, hash: remoteHash)
            }
            try applyingGuard { try write(remote, revision: remote.revision, modifiedAt: remote.modifiedAt, deviceID: remote.deviceID) }
            try setSyncState(remote.kind, remote.id, revision: remote.revision, hash: remoteHash)
            return .applied
        }
    }

    // MARK: conflicts

    /// Unresolved conflicts, oldest first.
    public func conflicts() throws -> [SyncConflict] {
        try query("SELECT id, kind, record_id, local_json, remote_json, detected_at FROM sync_conflicts WHERE resolved = 0 ORDER BY detected_at, rowid", []) {
            (Self.text($0, 0), Self.text($0, 1), Self.text($0, 2), Self.optText($0, 3), Self.optText($0, 4), sqlite3_column_int64($0, 5))
        }.compactMap { row in
            let d = JSONDecoder()
            guard let id = UUID(uuidString: row.0), let kind = SyncRecordKind(rawValue: row.1),
                  let remote = row.4.flatMap({ try? d.decode(SyncRecord.self, from: Data($0.utf8)) }) else { return nil }
            return SyncConflict(id: id, kind: kind, recordID: row.2, local: row.3.flatMap { try? d.decode(SyncRecord.self, from: Data($0.utf8)) },
                                remote: remote, detectedAt: Self.date(row.5))
        }
    }

    /// keepLocal: the local version wins and is re-sent with a revision above the remote one.
    /// keepRemote: the remote content is written as a new local edit (revision above both), so it reaches every peer;
    ///   fails with `.conflict` if its shortcut clashes with another local snippet (fix that first).
    /// keepBoth (snippets only): keepLocal, plus a copy of the remote snippet with a new id, a generated unique
    ///   shortcut (`conflict-xxxxxxxx`, delimiter trigger) and `enabled = false`, named "… (conflict copy)".
    ///   A remote tombstone has nothing to copy, so keepBoth equals keepLocal.
    /// The stored copies of both versions are erased once resolved.
    public func resolveConflict(_ id: UUID, resolution: SyncConflictResolution) throws {
        guard let conflict = try conflicts().first(where: { $0.id == id }) else { throw StoreError.notFound("conflict \(id.uuidString)") }
        let remote = conflict.remote
        if resolution == .keepBoth, remote.kind != .snippet { throw StoreError.invalid("keep both is only available for snippets") }
        try transaction {
            let local = try localRecord(remote.kind, remote.id, syncableOnly: false)
            let next = max(local?.revision ?? 0, remote.revision) + 1
            switch resolution {
            case .keepLocal, .keepBoth:
                if local != nil { try setRevision(remote.kind, remote.id, next, bump: true) }
                if resolution == .keepBoth, !remote.deleted { try insertConflictCopy(of: remote) }
            case .keepRemote:
                if let problem = try clashProblem(remote) { throw StoreError.conflict(problem) }
                if local == nil && remote.deleted {
                    try applyingGuard { try write(remote, revision: remote.revision, modifiedAt: remote.modifiedAt, deviceID: remote.deviceID) }
                } else {
                    try write(remote, revision: next, modifiedAt: Date(), deviceID: deviceID)
                }
            }
            // The user has now seen the remote version: what we send next is built on it, so its author (and anyone
            // holding it) applies our resolution instead of reporting a new conflict (no ping-pong between devices).
            // Both sides of the fork are acknowledged: devices holding either version accept it (see `baseHash`).
            if local != nil || resolution == .keepRemote {
                let old = try syncState(remote.kind, remote.id)
                try setSyncState(remote.kind, remote.id, revision: max(old?.revision ?? 0, remote.revision),
                                 hash: [old?.hash, try Self.contentHash(remote)].compactMap { $0 }.joined(separator: ","))
            }
            try run("UPDATE sync_conflicts SET resolved = 1, local_json = NULL, remote_json = NULL WHERE id = ?", [.text(id.uuidString)])
        }
    }

    // MARK: peers

    public func peers() throws -> [SyncPeer] {
        try query("""
            SELECT p.device_id, p.name, p.last_sequence, p.last_seen, p.removed, COALESCE(CAST(m.value AS INTEGER), 0) FROM sync_peers p
            LEFT JOIN meta m ON m.key = 'sync_peer_epoch.' || p.device_id ORDER BY p.name COLLATE NOCASE, p.device_id
            """, []) {
            SyncPeer(deviceID: Self.text($0, 0), name: Self.text($0, 1), lastSequence: sqlite3_column_int64($0, 2),
                     lastSeen: sqlite3_column_type($0, 3) == SQLITE_NULL ? nil : Self.date(sqlite3_column_int64($0, 3)),
                     removed: sqlite3_column_int64($0, 4) != 0, keyEpoch: UInt32(clamping: sqlite3_column_int64($0, 5)))
        }
    }

    /// Inserts or updates a peer. `lastSequence` and `keyEpoch` never move backwards and a removed peer stays removed
    /// (replay protection). `keyEpoch` is kept in `meta` (`sync_peer_epoch.<device id>`) to avoid a schema migration.
    public func upsertPeer(_ peer: SyncPeer) throws {
        guard Self.isValidDeviceID(peer.deviceID) else { throw StoreError.invalid("invalid device id") }
        try transaction {
            try run("""
                INSERT INTO sync_peers (device_id, name, last_sequence, last_seen, removed) VALUES (?, ?, ?, ?, ?)
                ON CONFLICT(device_id) DO UPDATE SET name = excluded.name, last_sequence = max(last_sequence, excluded.last_sequence),
                  last_seen = excluded.last_seen, removed = max(removed, excluded.removed)
                """, [.text(peer.deviceID), .text(String(peer.name.prefix(SnippetRules.maxNameLength))), .int(peer.lastSequence),
                      peer.lastSeen.map { .int(Self.ms($0)) } ?? .optText(nil), .int(peer.removed ? 1 : 0)])
            if peer.keyEpoch > 0 {
                try run("""
                    INSERT INTO meta (key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value
                    WHERE CAST(excluded.value AS INTEGER) > CAST(meta.value AS INTEGER)
                    """, [.text("sync_peer_epoch." + peer.deviceID), .text(String(peer.keyEpoch))])
            }
        }
    }

    /// Marks a peer removed. The row (and its last sequence) is kept so its old bundles stay rejected.
    public func removePeer(_ deviceID: String) throws {
        try transaction {
            try run("UPDATE sync_peers SET removed = 1 WHERE device_id = ?", [.text(deviceID)])
            if sqlite3_changes(db) == 0 { throw StoreError.notFound("peer \(deviceID)") }
        }
    }

    /// Device ids are `[A-Za-z0-9_-]{1,64}` (local ones are 32 lowercase hex characters, from migration v1).
    public static func isValidDeviceID(_ id: String) -> Bool {
        (1...64).contains(id.utf8.count) && id.utf8.allSatisfy { c in
            (c >= 48 && c <= 57) || (c >= 65 && c <= 90) || (c >= 97 && c <= 122) || c == 45 || c == 95
        }
    }

    // MARK: payloads and hashing

    struct FolderPayload: Codable {
        var id: UUID, name: String, createdAt: Date, modifiedAt: Date, revision: Int
    }

    struct VariablePayload: Codable {
        var name: String, value: String
        /// Extra key beyond the `{name, value}` contract, so a sensitive variable stays sensitive on other devices.
        var sensitive: Bool?
    }

    /// Snippet JSON plus `folderID` (folder identities are synced; the `folder` name is informational).
    struct SnippetPayload: Codable {
        var snippet: Snippet
        var folderID: UUID?
        private enum K: String, CodingKey { case folderID }
        init(snippet: Snippet, folderID: UUID?) { self.snippet = snippet; self.folderID = folderID }
        init(from decoder: Decoder) throws {
            snippet = try Snippet(from: decoder)
            folderID = try decoder.container(keyedBy: K.self).decodeIfPresent(UUID.self, forKey: .folderID)
        }
        func encode(to encoder: Encoder) throws {
            try snippet.encode(to: encoder)
            var c = encoder.container(keyedBy: K.self)
            try c.encodeIfPresent(folderID, forKey: .folderID)
        }
    }

    static func payloadEncoder() -> JSONEncoder {
        let e = JSONEncoder(); e.dateEncodingStrategy = .millisecondsSince1970; e.outputFormatting = [.sortedKeys]; return e
    }

    static func payloadDecoder() -> JSONDecoder {
        let d = JSONDecoder(); d.dateDecodingStrategy = .millisecondsSince1970; return d
    }

    /// What the user sees of a record (not its revision, timestamps or device), canonical JSON → SHA-256 hex.
    static func contentHash(_ r: SyncRecord) throws -> String {
        let canonical: Data
        if r.deleted {
            canonical = Data("{\"deleted\":true,\"kind\":\"\(r.kind.rawValue)\"}".utf8)
        } else {
            guard let payload = r.payload else { throw StoreError.invalid("\(r.kind.rawValue) \(r.id): missing payload") }
            let d = payloadDecoder()
            let e = payloadEncoder()
            switch r.kind {
            case .snippet:
                let p = try d.decode(SnippetPayload.self, from: payload)
                struct C: Encodable { let name, shortcut, content: String; let description: String?; let folderID: UUID?; let isTemplate: Bool
                    let trigger: String; let enabled: Bool }
                let s = p.snippet
                canonical = try e.encode(C(name: s.name, shortcut: s.shortcut, content: s.content, description: s.description, folderID: p.folderID,
                                           isTemplate: s.isTemplate, trigger: s.trigger.rawValue, enabled: s.enabled))
            case .folder:
                canonical = try e.encode(["name": try d.decode(FolderPayload.self, from: payload).name])
            case .variable:
                let v = try d.decode(VariablePayload.self, from: payload)
                canonical = try e.encode(VariablePayload(name: v.name, value: v.value, sensitive: v.sensitive ?? false))
            }
        }
        var digest = [UInt8](repeating: 0, count: Int(CC_SHA256_DIGEST_LENGTH))
        canonical.withUnsafeBytes { _ = CC_SHA256($0.baseAddress, CC_LONG(canonical.count), &digest) }
        return digest.map { String(format: "%02x", $0) }.joined()
    }

    /// Validates the envelope and payload of an incoming record and canonicalises its id.
    static func normalized(_ r: SyncRecord) throws -> SyncRecord {
        var r = r
        guard r.revision >= 1 else { throw StoreError.invalid("\(r.kind.rawValue) \(r.id): revision must be ≥ 1") }
        guard isValidDeviceID(r.deviceID) else { throw StoreError.invalid("\(r.kind.rawValue) \(r.id): invalid device id") }
        switch r.kind {
        case .snippet, .folder:
            guard let id = UUID(uuidString: r.id) else { throw StoreError.invalid("invalid \(r.kind.rawValue) id \(r.id)") }
            r.id = id.uuidString
        case .variable:
            guard TemplateNames.isValid(r.id) else { throw StoreError.invalid("invalid variable name “\(r.id)”") }
        }
        if r.deleted { r.payload = nil; return r }
        guard let payload = r.payload else { throw StoreError.invalid("\(r.kind.rawValue) \(r.id): missing payload") }
        let d = payloadDecoder()
        do {
            switch r.kind {
            case .snippet:
                let p = try d.decode(SnippetPayload.self, from: payload)
                guard p.snippet.id.uuidString == r.id else { throw StoreError.invalid("snippet payload id doesn't match record id") }
                do { try SnippetRules.validate(p.snippet) } catch let e as ValidationError { throw StoreError.invalid("\(p.snippet.shortcut): \(e.description)") }
                if p.snippet.isTemplate {
                    do { _ = try TemplateCompiler.compile(p.snippet.content) } catch { throw StoreError.invalid("\(p.snippet.shortcut): invalid template") }
                }
            case .folder:
                let f = try d.decode(FolderPayload.self, from: payload)
                guard f.id.uuidString == r.id else { throw StoreError.invalid("folder payload id doesn't match record id") }
                if let p = SnippetRules.folderNameProblem(f.name) { throw StoreError.invalid(p) }
            case .variable:
                let v = try d.decode(VariablePayload.self, from: payload)
                guard v.name == r.id else { throw StoreError.invalid("variable payload name doesn't match record id") }
                try checkVariable(v.name, v.value)
            }
        } catch let e as StoreError { throw e } catch {
            throw StoreError.invalid("\(r.kind.rawValue) \(r.id): unreadable payload")
        }
        return r
    }

    // MARK: private helpers

    /// The record's current local state (tombstones included). `syncableOnly` skips variables not marked synced.
    func localRecord(_ kind: SyncRecordKind, _ id: String, syncableOnly: Bool) throws -> SyncRecord? {
        let e = Self.payloadEncoder()
        switch kind {
        case .snippet:
            return try query("""
                SELECT s.id, s.name, s.shortcut, s.content, s.description, f.name, s.trigger, s.enabled, s.created_at, s.modified_at, s.revision,
                  s.folder_id, s.is_template, s.device_id, s.deleted
                FROM snippets s LEFT JOIN folders f ON f.id = s.folder_id AND f.deleted = 0 WHERE s.id = ?
                """, [.text(id)]) { st -> SyncRecord in
                let s = Self.snippet(st)
                let deleted = sqlite3_column_int64(st, 14) != 0
                return SyncRecord(kind: .snippet, id: id, revision: s.revision, modifiedAt: s.modifiedAt, deviceID: Self.text(st, 13),
                                  deleted: deleted, payload: deleted ? nil : try? e.encode(SnippetPayload(snippet: s, folderID: s.folderID)))
            }.first
        case .folder:
            return try query("SELECT id, name, created_at, modified_at, revision, device_id, deleted FROM folders WHERE id = ?", [.text(id)]) { st -> SyncRecord in
                let p = FolderPayload(id: UUID(uuidString: Self.text(st, 0)) ?? UUID(), name: Self.text(st, 1), createdAt: Self.date(sqlite3_column_int64(st, 2)),
                                      modifiedAt: Self.date(sqlite3_column_int64(st, 3)), revision: Int(sqlite3_column_int64(st, 4)))
                let deleted = sqlite3_column_int64(st, 6) != 0
                return SyncRecord(kind: .folder, id: id, revision: p.revision, modifiedAt: p.modifiedAt, deviceID: Self.text(st, 5),
                                  deleted: deleted, payload: deleted ? nil : try? e.encode(p))
            }.first
        case .variable:
            return try query("SELECT name, value, sensitive, modified_at, revision, device_id, deleted, synced FROM variables WHERE name = ?", [.text(id)]) { st -> SyncRecord? in
                // Local-only and sensitive variables never leave the device (S-18).
                if syncableOnly && (sqlite3_column_int64(st, 7) == 0 || sqlite3_column_int64(st, 2) != 0) { return nil }
                let deleted = sqlite3_column_int64(st, 6) != 0
                let p = VariablePayload(name: Self.text(st, 0), value: Self.text(st, 1), sensitive: sqlite3_column_int64(st, 2) != 0)
                return SyncRecord(kind: .variable, id: id, revision: Int(sqlite3_column_int64(st, 4)), modifiedAt: Self.date(sqlite3_column_int64(st, 3)),
                                  deviceID: Self.text(st, 5), deleted: deleted, payload: deleted ? nil : try? e.encode(p))
            }.first ?? nil
        }
    }

    /// Runs `body` with the journal triggers silenced. Must be inside a transaction, so no other connection ever sees
    /// the marker and a rollback removes it.
    func applyingGuard(_ body: () throws -> Void) throws {
        precondition(inTransaction, "applyingGuard needs an open transaction")
        try run("INSERT OR REPLACE INTO meta (key, value) VALUES ('sync_applying', '1')", [])
        defer { try? run("DELETE FROM meta WHERE key = 'sync_applying'", []) }
        try body()
    }

    func syncState(_ kind: SyncRecordKind, _ id: String) throws -> (revision: Int, hash: String)? {
        try query("SELECT synced_revision, synced_hash FROM sync_state WHERE kind = ? AND record_id = ?", [.text(kind.rawValue), .text(id)]) {
            (Int(sqlite3_column_int64($0, 0)), Self.text($0, 1))
        }.first
    }

    func setSyncState(_ kind: SyncRecordKind, _ id: String, revision: Int, hash: String) throws {
        try run("""
            INSERT INTO sync_state (kind, record_id, synced_revision, synced_hash) VALUES (?, ?, ?, ?)
            ON CONFLICT(kind, record_id) DO UPDATE SET synced_revision = excluded.synced_revision, synced_hash = excluded.synced_hash
            """, [.text(kind.rawValue), .text(id), .int(Int64(revision)), .text(hash)])
    }

    /// `bump`: a local edit (new modifiedAt and device, journaled unless guarded).
    func setRevision(_ kind: SyncRecordKind, _ id: String, _ revision: Int, bump: Bool) throws {
        let (table, key) = Self.table(kind)
        if bump {
            try run("UPDATE \(table) SET revision = ?, modified_at = ?, device_id = ? WHERE \(key) = ?",
                    [.int(Int64(revision)), .int(Self.ms(Date())), .text(deviceID), .text(id)])
        } else {
            try run("UPDATE \(table) SET revision = ? WHERE \(key) = ?", [.int(Int64(revision)), .text(id)])
        }
    }

    static func table(_ kind: SyncRecordKind) -> (String, String) {
        switch kind {
        case .snippet: return ("snippets", "id")
        case .folder: return ("folders", "id")
        case .variable: return ("variables", "name")
        }
    }

    /// Why writing `r` would break a local uniqueness rule (shortcut conflicts, folder names), or nil.
    func clashProblem(_ r: SyncRecord) throws -> String? {
        guard !r.deleted, let payload = r.payload else { return nil }
        switch r.kind {
        case .snippet:
            let s = try Self.payloadDecoder().decode(SnippetPayload.self, from: payload).snippet
            let others = try query("SELECT shortcut, trigger FROM snippets WHERE deleted = 0 AND id != ?", [.text(r.id)]) {
                (shortcut: Self.text($0, 0), trigger: Trigger(rawValue: Self.text($0, 1)) ?? .immediate)
            }
            return SnippetRules.conflicts(in: others + [(s.shortcut, s.trigger)], focus: [s.shortcut]).first?.description
        case .folder:
            let name = try Self.payloadDecoder().decode(FolderPayload.self, from: payload).name.trimmingCharacters(in: .whitespacesAndNewlines)
            let taken = try scalarInt("SELECT 1 FROM folders WHERE deleted = 0 AND name = ? COLLATE NOCASE AND id != ?", [.text(name), .text(r.id)]) != nil
            return taken ? "a folder named “\(name)” already exists" : nil
        case .variable:
            return nil
        }
    }

    /// Stores `remote` as a conflict (deduplicated: the same remote version is recorded once; once resolved, a
    /// re-delivery of it is ignored).
    func recordConflict(local: SyncRecord?, remote: SyncRecord, hash: String) throws -> SyncApplyResult {
        let existing = try query("SELECT id, resolved FROM sync_conflicts WHERE kind = ? AND record_id = ? AND remote_revision = ? AND remote_hash = ?",
                                 [.text(remote.kind.rawValue), .text(remote.id), .int(Int64(remote.revision)), .text(hash)]) {
            (Self.text($0, 0), sqlite3_column_int64($0, 1) != 0)
        }.first
        if let existing {
            if existing.1 { return .olderIgnored }
            if let id = UUID(uuidString: existing.0) { return .conflict(id) }
        }
        let id = UUID()
        let e = JSONEncoder()
        let localJSON = try local.map { String(decoding: try e.encode($0), as: UTF8.self) }
        try run("""
            INSERT INTO sync_conflicts (id, kind, record_id, local_json, remote_json, remote_revision, remote_hash, detected_at)
            VALUES (?, ?, ?, ?, ?, ?, ?, ?)
            """, [.text(id.uuidString), .text(remote.kind.rawValue), .text(remote.id), .optText(localJSON),
                  .text(String(decoding: try e.encode(remote), as: UTF8.self)), .int(Int64(remote.revision)), .text(hash), .int(Self.ms(Date()))])
        return .conflict(id)
    }

    /// Writes a record's content (upsert or tombstone) with the given envelope. Callers check clashes first.
    func write(_ r: SyncRecord, revision: Int, modifiedAt: Date, deviceID device: String) throws {
        let rev = Int64(revision), at = Self.ms(modifiedAt)
        let d = Self.payloadDecoder()
        switch (r.kind, r.deleted) {
        case (.snippet, true):
            try run("""
                INSERT INTO snippets (id, name, shortcut, content, created_at, modified_at, revision, device_id, deleted) VALUES (?, '', '', '', ?, ?, ?, ?, 1)
                ON CONFLICT(id) DO UPDATE SET deleted = 1, name = '', content = '', description = NULL, folder = NULL, folder_id = NULL,
                  revision = excluded.revision, modified_at = excluded.modified_at, device_id = excluded.device_id
                """, [.text(r.id), .int(at), .int(at), .int(rev), .text(device)])
        case (.snippet, false):
            let p = try d.decode(SnippetPayload.self, from: r.payload ?? Data())
            let s = p.snippet
            // A folder that hasn't arrived (or was deleted here) leaves the snippet unfiled.
            let folderID = try p.folderID.flatMap { id in
                try scalarInt("SELECT 1 FROM folders WHERE deleted = 0 AND id = ?", [.text(id.uuidString)]) != nil ? id.uuidString : nil
            }
            try run("""
                INSERT INTO snippets (id, name, shortcut, content, description, folder_id, is_template, trigger, enabled, created_at, modified_at,
                  revision, device_id, deleted) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0)
                ON CONFLICT(id) DO UPDATE SET name = excluded.name, shortcut = excluded.shortcut, content = excluded.content,
                  description = excluded.description, folder = NULL, folder_id = excluded.folder_id, is_template = excluded.is_template,
                  trigger = excluded.trigger, enabled = excluded.enabled, modified_at = excluded.modified_at, revision = excluded.revision,
                  device_id = excluded.device_id, deleted = 0
                """, [.text(r.id), .text(s.name), .text(s.shortcut), .text(s.content), .optText(s.description), .optText(folderID),
                      .int(s.isTemplate ? 1 : 0), .text(s.trigger.rawValue), .int(s.enabled ? 1 : 0), .int(Self.ms(s.createdAt)), .int(at), .int(rev),
                      .text(device)])
        case (.folder, true):
            // The peer's snippet edits that unfiled these snippets arrive as their own records; don't bump them here.
            try run("UPDATE snippets SET folder_id = NULL WHERE folder_id = ?", [.text(r.id)])
            try run("""
                INSERT INTO folders (id, name, created_at, modified_at, revision, device_id, deleted) VALUES (?, '', ?, ?, ?, ?, 1)
                ON CONFLICT(id) DO UPDATE SET deleted = 1, revision = excluded.revision, modified_at = excluded.modified_at, device_id = excluded.device_id
                """, [.text(r.id), .int(at), .int(at), .int(rev), .text(device)])
        case (.folder, false):
            let f = try d.decode(FolderPayload.self, from: r.payload ?? Data())
            try run("""
                INSERT INTO folders (id, name, created_at, modified_at, revision, device_id, deleted) VALUES (?, ?, ?, ?, ?, ?, 0)
                ON CONFLICT(id) DO UPDATE SET name = excluded.name, modified_at = excluded.modified_at, revision = excluded.revision,
                  device_id = excluded.device_id, deleted = 0
                """, [.text(r.id), .text(f.name.trimmingCharacters(in: .whitespacesAndNewlines)), .int(Self.ms(f.createdAt)), .int(at), .int(rev), .text(device)])
        case (.variable, true):
            try run("""
                INSERT INTO variables (name, value, modified_at, synced, revision, device_id, deleted) VALUES (?, '', ?, 1, ?, ?, 1)
                ON CONFLICT(name) DO UPDATE SET value = '', deleted = 1, synced = 1, modified_at = excluded.modified_at,
                  revision = excluded.revision, device_id = excluded.device_id
                """, [.text(r.id), .int(at), .int(rev), .text(device)])
        case (.variable, false):
            let v = try d.decode(VariablePayload.self, from: r.payload ?? Data())
            // Sensitive is this Mac's choice (peers never send sensitive variables): a remote update must not clear it,
            // or the variable would start syncing and enter backups again.
            try run("""
                INSERT INTO variables (name, value, modified_at, synced, sensitive, revision, device_id, deleted) VALUES (?, ?, ?, 1, ?, ?, ?, 0)
                ON CONFLICT(name) DO UPDATE SET value = excluded.value, synced = 1, sensitive = MAX(variables.sensitive, excluded.sensitive), modified_at = excluded.modified_at,
                  revision = excluded.revision, device_id = excluded.device_id, deleted = 0
                """, [.text(r.id), .text(v.value), .int(at), .int(v.sensitive == true ? 1 : 0), .int(rev), .text(device)])
        }
    }

    /// keepBoth: the remote snippet as a new, disabled local snippet under a shortcut that clashes with nothing.
    func insertConflictCopy(of remote: SyncRecord) throws {
        var s = try Self.payloadDecoder().decode(SnippetPayload.self, from: remote.payload ?? Data()).snippet
        s.id = UUID()
        s.name = String(s.name.prefix(SnippetRules.maxNameLength - 16)) + " (conflict copy)"
        s.enabled = false
        s.trigger = .delimiter
        s.revision = 1
        s.createdAt = Date(); s.modifiedAt = s.createdAt
        s.folder = nil
        s.folderID = nil
        for _ in 0..<20 {
            s.shortcut = "conflict-" + UUID().uuidString.prefix(8).lowercased()
            if (try? checkConflicts(for: s, excluding: nil)) != nil {
                try validate(s)
                try insertRow(s)
                return
            }
        }
        throw StoreError.conflict("couldn't find a free shortcut for the conflict copy")
    }
}
