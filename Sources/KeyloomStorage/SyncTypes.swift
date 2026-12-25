import Foundation

// Contract types shared by KeyloomStorage (implements the sync record APIs) and KeyloomSync (engine, transport,
// crypto). Defined by the lead before Wave 1; owned by Agent B afterwards. Changing them requires telling the lead.

public enum SyncRecordKind: String, Codable, Sendable, CaseIterable {
    case snippet, folder, variable
}

/// One versioned record as it travels between devices (inside an encrypted bundle). `payload` is the record's JSON
/// (a `Snippet`, a `Folder`, or a variable `{name, value}`); nil for tombstones.
public struct SyncRecord: Codable, Equatable, Sendable {
    public var kind: SyncRecordKind
    public var id: String
    public var revision: Int
    public var modifiedAt: Date
    public var deviceID: String
    public var deleted: Bool
    public var payload: Data?
    /// The revision the author had last synced (agreed with peers) before making this change; nil if it never synced
    /// or the sender predates the field. A receiver whose own copy changed since sync applies the record only when
    /// `baseRevision` equals its local revision (the author saw that version); otherwise it records a conflict.
    public var baseRevision: Int?
    /// Content hash of that base version. Revision numbers are per-record counters that collide across devices
    /// (two Macs can each make "revision 3"), so a receiver treats `baseRevision == L` as "the author saw our version"
    /// only when this hash matches too. A resolved conflict acknowledges both versions of the fork, so this may be a
    /// comma-separated list. Nil from senders that predate the field (then the revision alone decides).
    public var baseHash: String?

    public init(kind: SyncRecordKind, id: String, revision: Int, modifiedAt: Date, deviceID: String, deleted: Bool, payload: Data?,
                baseRevision: Int? = nil, baseHash: String? = nil) {
        self.kind = kind; self.id = id; self.revision = revision; self.modifiedAt = modifiedAt
        self.deviceID = deviceID; self.deleted = deleted; self.payload = payload; self.baseRevision = baseRevision
        self.baseHash = baseHash
    }
}

public enum SyncApplyResult: Equatable, Sendable {
    /// The remote version was stored.
    case applied
    /// Same content already present (idempotent re-delivery).
    case unchanged
    /// The local copy is newer and the remote one adds nothing.
    case olderIgnored
    /// Both sides changed since the last sync: local kept, remote preserved as a conflict for the user.
    case conflict(UUID)
}

public enum SyncConflictResolution: String, Codable, Sendable {
    case keepLocal, keepRemote, keepBoth
}

public struct SyncConflict: Identifiable, Equatable, Sendable {
    public var id: UUID
    public var kind: SyncRecordKind
    public var recordID: String
    public var local: SyncRecord?
    public var remote: SyncRecord
    public var detectedAt: Date

    public init(id: UUID, kind: SyncRecordKind, recordID: String, local: SyncRecord?, remote: SyncRecord, detectedAt: Date) {
        self.id = id; self.kind = kind; self.recordID = recordID; self.local = local; self.remote = remote; self.detectedAt = detectedAt
    }
}

public struct SyncPeer: Equatable, Sendable {
    public var deviceID: String
    public var name: String
    /// Highest bundle sequence applied from this peer (replay protection).
    public var lastSequence: Int64
    public var lastSeen: Date?
    public var removed: Bool
    /// Newest sync key epoch this peer is known to have adopted (0 = unknown). Its later bundles sealed with an older
    /// epoch can only come from a removed Mac. Never moves backwards.
    public var keyEpoch: UInt32

    public init(deviceID: String, name: String, lastSequence: Int64, lastSeen: Date?, removed: Bool, keyEpoch: UInt32 = 0) {
        self.deviceID = deviceID; self.name = name; self.lastSequence = lastSequence; self.lastSeen = lastSeen; self.removed = removed
        self.keyEpoch = keyEpoch
    }
}
