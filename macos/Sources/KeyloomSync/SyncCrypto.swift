import Compression
import CryptoKit
import Foundation
import KeyloomStorage

// Keys, recovery codes and the authenticated envelope used for bundles and manifests. Format: docs/sync-format.md at the repository root.

public enum SyncError: Error, Equatable, Sendable, CustomStringConvertible {
    case noKeys
    case badMagic
    case unsupportedVersion(UInt8)
    case wrongKind
    case unknownKey(UInt32)
    case authenticationFailed
    case oversize
    case malformed(String)
    case invalidDeviceID(String)
    case deviceMismatch(expected: String, found: String)
    case sequenceMismatch(expected: Int64, found: Int64)
    /// A bundle at or below the last applied sequence was offered for application.
    case replay(deviceID: String, sequence: Int64, lastApplied: Int64)
    /// The next bundle starts after what was applied: an earlier bundle hasn't arrived yet.
    case gap(deviceID: String, lastApplied: Int64, bundlePrevious: Int64)
    /// An authentic but older manifest (or a peer re-exporting): state is not rolled back.
    case manifestRollback(deviceID: String, manifest: Int64, lastApplied: Int64)
    /// A bundle sealed with an older key epoch than the device already uses: written by a removed Mac.
    case retiredKey(deviceID: String, keyID: UInt32, peerEpoch: UInt32)
    case keyIDCollision(UInt32)
    case transport(String)
    case database(String)
    case keyStore(Int32)
    /// The key file was locked with a new password on another device.
    case passwordRequired
    case wrongPassword
    case passwordTooShort(Int)
    /// The location holds devices from before sync passwords and no key file.
    case passwordNotSet

    public var description: String {
        switch self {
        case .noKeys: "Sync isn't set up on this device. Turn sync off, then set it up again with your sync password."
        case .badMagic: "Not a Keyloom sync file."
        case .unsupportedVersion(let v): "Unsupported sync format version \(v)."
        case .wrongKind: "Unexpected sync file type."
        case .unknownKey(let id): "Encrypted with a newer key (\(id)). Enter your sync password in Settings → Sync."
        case .authenticationFailed: "Authentication failed: wrong key or the file was modified."
        case .oversize: "Sync file exceeds the size or record limit."
        case .malformed(let why): "Malformed sync file: \(why)."
        case .invalidDeviceID(let id): "Invalid device identifier \"\(id)\"."
        case .deviceMismatch(let e, let f): "File claims device \(f) but sits in \(e)'s folder."
        case .sequenceMismatch(let e, let f): "File name says sequence \(e) but the file says \(f)."
        case .replay(let d, let s, let l): "Replayed bundle \(s) from \(d) (already applied \(l))."
        case .gap(let d, let l, let p): "Waiting for bundles \(l + 1)…\(p) from \(d)."
        case .manifestRollback(let d, let m, let l): "Manifest of \(d) went back to \(m) (applied \(l))."
        case .retiredKey(let d, let k, let e): "Bundle in \(d)'s folder uses retired key \(k) (it already uses \(e)): likely a removed Mac."
        case .keyIDCollision(let id): "This device's key \(id) belongs to another sync group. Turn sync off, then set it up again with your sync password."
        case .transport(let why): "Sync folder error: \(why)."
        case .database(let why): "Database error: \(why)."
        case .keyStore(let status): "Keychain error \(status)."
        case .passwordRequired: "The sync password was changed on another device. Enter the new one in Settings → Sync."
        case .wrongPassword: "That isn't the sync password for this location. If sync is set up on another device, enter the password you chose there."
        case .passwordTooShort(let n): "Use at least \(n) characters for the sync password."
        case .passwordNotSet: "This location is used by a Mac that has no sync password yet. On that Mac, choose Settings → Sync → Set Sync Password, then try again."
        }
    }
}

public struct SyncLimits: Equatable, Sendable {
    public var maxEnvelopeBytes = 8 << 20
    public var maxPlaintextBytes = 8 << 20
    public var maxRecordsPerBundle = 10_000
    public var maxBundlesPushedPerRun = 16
    public var maxBundlesPulledPerRun = 64
    public init() {}
}

/// Device identifiers become folder names, so they are restricted (no path separators, no dot files).
public func isValidSyncDeviceID(_ id: String) -> Bool {
    (1...64).contains(id.utf8.count) && id.utf8.allSatisfy { c in
        (c >= 0x30 && c <= 0x39) || (c >= 0x41 && c <= 0x5A) || (c >= 0x61 && c <= 0x7A) || c == 0x2D || c == 0x5F
    } && id.first != "-"
}

// MARK: - Keyring

/// Random 256-bit secrets, one per key epoch. The newest (`currentKeyID`) encrypts; older ones only decrypt.
public struct SyncKeyring: Codable, Equatable, Sendable, CustomStringConvertible, CustomDebugStringConvertible {
    public struct Epoch: Codable, Equatable, Sendable {
        public var id: UInt32
        var secret: Data
    }

    public private(set) var currentKeyID: UInt32
    private(set) var epochs: [Epoch]
    /// Opens the key file (SyncPassword). nil for a group set up before sync passwords.
    var password: SyncPasswordKey?

    public var hasPassword: Bool { password != nil }

    public var keyIDs: [UInt32] { epochs.map(\.id).sorted() }
    /// Never prints secrets.
    public var description: String { "SyncKeyring(current: \(currentKeyID), epochs: \(keyIDs))" }
    public var debugDescription: String { description }

    /// Tells two keyrings apart without keeping their secrets around: SHA-256 over every epoch's id and secret, in id
    /// order. It can't recover a secret, but treat it as sensitive anyway: compare it in memory, never log or store it.
    public var comparisonDigest: Data {
        var hash = SHA256()
        for epoch in epochs.sorted(by: { $0.id < $1.id }) {
            withUnsafeBytes(of: epoch.id.bigEndian) { hash.update(bufferPointer: $0) }
            hash.update(data: epoch.secret)
        }
        return Data(hash.finalize())
    }

    /// A new sync group with a fresh random secret (epoch 1).
    public static func generate() -> SyncKeyring {
        SyncKeyring(currentKeyID: 1, epochs: [Epoch(id: 1, secret: randomSecret())])
    }

    /// Pairing: replaces whatever this device had with the group's current key.
    public init(recoveryCode: String) throws {
        let (id, secret) = try SyncRecoveryCode.decode(recoveryCode)
        self.init(currentKeyID: id, epochs: [Epoch(id: id, secret: secret)])
    }

    private init(currentKeyID: UInt32, epochs: [Epoch], password: SyncPasswordKey? = nil) {
        self.currentKeyID = currentKeyID; self.epochs = epochs; self.password = password
    }

    /// The current epoch as text: sealed in the key file, never shown (older epochs travel in encrypted manifests).
    public var recoveryCode: String { SyncRecoveryCode.encode(keyID: currentKeyID, secret: secret(currentKeyID)!) }

    /// New random epoch; older ones stay for reading existing bundles.
    public func rotated() -> SyncKeyring {
        let id = (epochs.map(\.id).max() ?? 0) + 1
        return SyncKeyring(currentKeyID: id, epochs: epochs + [Epoch(id: id, secret: Self.randomSecret())], password: password)
    }

    /// After another device rotated: adds the code's epoch, keeping older ones read-only. Never downgrades.
    public func adopting(recoveryCode: String) throws -> SyncKeyring {
        let (id, secret) = try SyncRecoveryCode.decode(recoveryCode)
        if let existing = self.secret(id) {
            guard existing == secret else { throw SyncError.keyIDCollision(id) }
            return self
        }
        return SyncKeyring(currentKeyID: max(id, currentKeyID), epochs: epochs + [Epoch(id: id, secret: secret)], password: password)
    }

    var retiredEpochs: [Epoch] { epochs.filter { $0.id != currentKeyID }.sorted { $0.id < $1.id } }

    /// Learns older epochs from a manifest sealed with the *current* key. Only ids below the current one, never replaced.
    mutating func mergeRetired(_ others: [Epoch]) -> Bool {
        var changed = false
        for e in others where e.id < currentKeyID && secret(e.id) == nil && e.secret.count == 32 {
            epochs.append(e); changed = true
        }
        return changed
    }

    func secret(_ id: UInt32) -> Data? { epochs.first { $0.id == id }?.secret }

    func key(_ id: UInt32, purpose: SyncEnvelope.Kind) -> SymmetricKey? {
        secret(id).map { Self.derive(secret: $0, keyID: id, purpose: purpose) }
    }

    static func derive(secret: Data, keyID: UInt32, purpose: SyncEnvelope.Kind) -> SymmetricKey {
        let label = purpose == .bundle ? "bundle" : "manifest"
        return HKDF<SHA256>.deriveKey(inputKeyMaterial: SymmetricKey(data: secret), salt: Data("keyloom-sync".utf8),
                                      info: Data("keyloom.sync.v1.\(label).epoch\(keyID)".utf8), outputByteCount: 32)
    }

    static func randomSecret() -> Data { SymmetricKey(size: .bits256).withUnsafeBytes { Data($0) } }
}

// MARK: - Recovery code

public enum RecoveryCodeError: Error, Equatable, Sendable {
    case invalidCharacter(Character)
    case wrongLength(Int)
    case checksumMismatch
    case unsupportedVersion(UInt8)
}

/// 40 bytes = version (1) + key id (4, big-endian) + secret (32) + first 3 bytes of SHA-256 over the rest,
/// written as 64 Crockford base32 characters in 16 groups of 4.
public enum SyncRecoveryCode {
    static let alphabet = Array("0123456789ABCDEFGHJKMNPQRSTVWXYZ")

    public static func encode(keyID: UInt32, secret: Data) -> String {
        var bytes = Data([1]) + bigEndian(keyID) + secret
        bytes += SHA256.hash(data: bytes).prefix(3)
        var chars: [Character] = []
        var buffer: UInt32 = 0, bits = 0
        for b in bytes {
            buffer = (buffer << 8) | UInt32(b); bits += 8
            while bits >= 5 { bits -= 5; chars.append(alphabet[Int((buffer >> UInt32(bits)) & 31)]) }
            buffer &= (1 << UInt32(bits)) - 1
        }
        return stride(from: 0, to: chars.count, by: 4).map { String(chars[$0..<min($0 + 4, chars.count)]) }.joined(separator: "-")
    }

    public static func decode(_ code: String) throws -> (keyID: UInt32, secret: Data) {
        var values: [UInt32] = []
        for ch in code.uppercased() where ch != "-" && !ch.isWhitespace {
            let mapped: Character = ch == "O" ? "0" : (ch == "I" || ch == "L") ? "1" : ch
            guard let v = alphabet.firstIndex(of: mapped) else { throw RecoveryCodeError.invalidCharacter(ch) }
            values.append(UInt32(v))
        }
        guard values.count == 64 else { throw RecoveryCodeError.wrongLength(values.count) }
        var bytes = Data()
        var buffer: UInt32 = 0, bits = 0
        for v in values {
            buffer = (buffer << 5) | v; bits += 5
            if bits >= 8 { bits -= 8; bytes.append(UInt8((buffer >> UInt32(bits)) & 0xFF)) }
            buffer &= (1 << UInt32(bits)) - 1
        }
        guard Data(SHA256.hash(data: bytes.prefix(37)).prefix(3)) == bytes.suffix(3) else { throw RecoveryCodeError.checksumMismatch }
        guard bytes[0] == 1 else { throw RecoveryCodeError.unsupportedVersion(bytes[0]) }
        let id = bytes[1..<5].reduce(UInt32(0)) { $0 << 8 | UInt32($1) }
        return (id, Data(bytes[5..<37]))
    }
}

// MARK: - Envelope

public struct SyncEnvelopeHeader: Equatable, Sendable {
    public var kind: SyncEnvelope.Kind
    public var keyID: UInt32
    public var deviceID: String
    public var sequence: Int64
    /// Bundles: the sequence of the previous bundle from this device (the bundle covers journal entries (previous, sequence]).
    public var previous: Int64
    /// Informational only: ordering never depends on clocks.
    public var createdAt: Date
}

/// magic "KLSB" | version u8 (1) | kind u8 | flags u8 (bit0 = LZFSE) | deviceID length u8 | keyID u32 | sequence u64 |
/// previous u64 | createdAt ms i64 | deviceID UTF-8 | AES-GCM nonce (12) | ciphertext | tag (16). Integers big-endian.
/// Everything before the nonce is the additional authenticated data.
public enum SyncEnvelope {
    public enum Kind: UInt8, Sendable { case bundle = 1, manifest = 2 }
    static let magic = Data("KLSB".utf8)
    static let version: UInt8 = 1
    static let fixedHeader = 36

    static func seal(_ plaintext: Data, header: SyncEnvelopeHeader, keyring: SyncKeyring, limits: SyncLimits) throws -> Data {
        guard plaintext.count <= limits.maxPlaintextBytes else { throw SyncError.oversize }
        guard isValidSyncDeviceID(header.deviceID) else { throw SyncError.invalidDeviceID(header.deviceID) }
        guard let key = keyring.key(header.keyID, purpose: header.kind) else { throw SyncError.unknownKey(header.keyID) }
        let compressed = compress(plaintext)
        var aad = magic
        aad += [version, header.kind.rawValue, compressed == nil ? 0 : 1, UInt8(header.deviceID.utf8.count)]
        aad += bigEndian(header.keyID) + bigEndian(UInt64(bitPattern: header.sequence)) + bigEndian(UInt64(bitPattern: header.previous))
        aad += bigEndian(UInt64(bitPattern: Int64((header.createdAt.timeIntervalSince1970 * 1000).rounded())))
        aad += Data(header.deviceID.utf8)
        let sealed = try AES.GCM.seal(compressed ?? plaintext, using: key, authenticating: aad)
        let out = aad + sealed.combined!
        guard out.count <= limits.maxEnvelopeBytes else { throw SyncError.oversize }
        return out
    }

    static func open(_ data: Data, kind: Kind, keyring: SyncKeyring, limits: SyncLimits) throws -> (SyncEnvelopeHeader, Data) {
        let data = Data(data) // zero-based indices
        guard data.count <= limits.maxEnvelopeBytes else { throw SyncError.oversize }
        guard data.count >= 4, data.prefix(4) == magic else { throw SyncError.badMagic }
        guard data.count >= 5, data[4] == version else { throw SyncError.unsupportedVersion(data.count >= 5 ? data[4] : 0) }
        guard data.count >= fixedHeader else { throw SyncError.malformed("truncated header") }
        guard data[5] == kind.rawValue else { throw SyncError.wrongKind }
        let flags = data[6], idLength = Int(data[7])
        guard flags & ~1 == 0 else { throw SyncError.malformed("unknown flags") }
        let headerEnd = fixedHeader + idLength
        guard data.count >= headerEnd + 12 + 16 else { throw SyncError.malformed("truncated") }
        guard let deviceID = String(data: data[fixedHeader..<headerEnd], encoding: .utf8), isValidSyncDeviceID(deviceID) else {
            throw SyncError.malformed("device id")
        }
        let header = SyncEnvelopeHeader(
            kind: kind, keyID: UInt32(readUInt(data, 8, 4)), deviceID: deviceID,
            sequence: Int64(bitPattern: readUInt(data, 12, 8)), previous: Int64(bitPattern: readUInt(data, 20, 8)),
            createdAt: Date(timeIntervalSince1970: Double(Int64(bitPattern: readUInt(data, 28, 8))) / 1000))
        guard let key = keyring.key(header.keyID, purpose: kind) else { throw SyncError.unknownKey(header.keyID) }
        let body: Data
        do {
            body = try AES.GCM.open(AES.GCM.SealedBox(combined: data[headerEnd...]), using: key, authenticating: data[..<headerEnd])
        } catch {
            throw SyncError.authenticationFailed
        }
        return (header, flags & 1 == 1 ? try decompress(body, limit: limits.maxPlaintextBytes) : body)
    }

    /// nil when compression doesn't help.
    static func compress(_ input: Data) -> Data? {
        guard !input.isEmpty else { return nil }
        var out = Data(count: input.count)
        let n = out.withUnsafeMutableBytes { dst in
            input.withUnsafeBytes { src in
                compression_encode_buffer(dst.bindMemory(to: UInt8.self).baseAddress!, input.count,
                                          src.bindMemory(to: UInt8.self).baseAddress!, input.count, nil, COMPRESSION_LZFSE)
            }
        }
        return n == 0 ? nil : out.prefix(n)
    }

    /// Bounded: output that would exceed `limit` is rejected (no decompression bombs).
    static func decompress(_ input: Data, limit: Int) throws -> Data {
        guard !input.isEmpty else { throw SyncError.malformed("empty compressed payload") }
        var out = Data(count: limit + 1)
        let n = out.withUnsafeMutableBytes { dst in
            input.withUnsafeBytes { src in
                compression_decode_buffer(dst.bindMemory(to: UInt8.self).baseAddress!, limit + 1,
                                          src.bindMemory(to: UInt8.self).baseAddress!, input.count, nil, COMPRESSION_LZFSE)
            }
        }
        guard n > 0 else { throw SyncError.malformed("compressed payload") }
        guard n <= limit else { throw SyncError.oversize }
        return out.prefix(n)
    }
}

// MARK: - Bundle and manifest payloads

public enum SyncBundle {
    public static func encode(records: [SyncRecord], deviceID: String, sequence: Int64, previous: Int64, createdAt: Date,
                              keyring: SyncKeyring, limits: SyncLimits = SyncLimits()) throws -> Data {
        guard records.count <= limits.maxRecordsPerBundle else { throw SyncError.oversize }
        let header = SyncEnvelopeHeader(kind: .bundle, keyID: keyring.currentKeyID, deviceID: deviceID, sequence: sequence,
                                        previous: previous, createdAt: createdAt)
        return try SyncEnvelope.seal(try JSONEncoder().encode(records), header: header, keyring: keyring, limits: limits)
    }

    public static func decode(_ data: Data, keyring: SyncKeyring,
                              limits: SyncLimits = SyncLimits()) throws -> (header: SyncEnvelopeHeader, records: [SyncRecord]) {
        let (header, body) = try SyncEnvelope.open(data, kind: .bundle, keyring: keyring, limits: limits)
        guard header.previous >= 0, header.sequence > header.previous else { throw SyncError.malformed("sequence range") }
        let records: [SyncRecord]
        do { records = try JSONDecoder().decode([SyncRecord].self, from: body) } catch { throw SyncError.malformed("records") }
        guard records.count <= limits.maxRecordsPerBundle else { throw SyncError.oversize }
        return (header, records)
    }
}

/// Per-device metadata, sealed like a bundle. `retiredKeys` lets a device paired after a rotation read older bundles;
/// it is only trusted when sealed with the current key.
struct SyncManifest: Codable, Equatable {
    var deviceID: String
    var name: String
    var latestSequence: Int64
    var retiredKeys: [SyncKeyring.Epoch]

    func seal(keyring: SyncKeyring, createdAt: Date, limits: SyncLimits) throws -> Data {
        let header = SyncEnvelopeHeader(kind: .manifest, keyID: keyring.currentKeyID, deviceID: deviceID,
                                        sequence: latestSequence, previous: 0, createdAt: createdAt)
        return try SyncEnvelope.seal(try JSONEncoder().encode(self), header: header, keyring: keyring, limits: limits)
    }

    static func open(_ data: Data, deviceID: String, keyring: SyncKeyring, limits: SyncLimits) throws -> (keyID: UInt32, manifest: SyncManifest) {
        let (header, body) = try SyncEnvelope.open(data, kind: .manifest, keyring: keyring, limits: limits)
        let m: SyncManifest
        do { m = try JSONDecoder().decode(SyncManifest.self, from: body) } catch { throw SyncError.malformed("manifest") }
        guard header.deviceID == deviceID else { throw SyncError.deviceMismatch(expected: deviceID, found: header.deviceID) }
        guard m.deviceID == deviceID, m.latestSequence == header.sequence, m.latestSequence >= 0 else { throw SyncError.malformed("manifest fields") }
        return (header.keyID, m)
    }
}

func bigEndian<T: FixedWidthInteger>(_ v: T) -> Data { withUnsafeBytes(of: v.bigEndian) { Data($0) } }

private func readUInt(_ data: Data, _ offset: Int, _ count: Int) -> UInt64 {
    data[offset..<offset + count].reduce(UInt64(0)) { $0 << 8 | UInt64($1) }
}
