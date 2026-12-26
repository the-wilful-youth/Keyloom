import CommonCrypto
import CryptoKit
import Foundation

/// The key derived from the sync password, kept on each device with its keyring so the password is typed only once.
/// It opens the key file; on its own it can't decrypt synced data. Never logged.
public struct SyncPasswordKey: Codable, Equatable, Sendable {
    public let salt: Data
    public let iterations: Int
    let key: Data
}

/// Where the group's key file lives: next to the synced files (folder root, or the account's app folder).
public protocol SyncKeyFileStorage: AnyObject {
    func readKeyFile() throws -> Data?
    func writeKeyFile(_ data: Data) throws
}

/// The sync password locks the group's key in a file stored next to the synced files, so a new device needs only the
/// location and the password. The storage provider never sees the password or the key. Format:
/// docs/sync-format.md at the repository root, "Sync key file".
public enum SyncPassword {
    public static let minimumLength = 10
    /// PBKDF2-HMAC-SHA256 rounds for a new password (OWASP 2023 guidance).
    public static let defaultIterations = 600_000
    static let iterationRange = 100_000...10_000_000
    static let aad = Data("keyloom.sync-key.v1".utf8)

    struct File: Codable {
        var version: Int
        var kdf: String
        var iterations: Int
        var salt: Data
        var sealed: Data
    }

    public static func validate(_ password: String) throws {
        guard password.count >= minimumLength else { throw SyncError.passwordTooShort(minimumLength) }
    }

    /// NFC first, so the same password typed on another system derives the same key.
    static func derive(_ password: String, salt: Data, iterations: Int) -> SyncPasswordKey {
        let bytes = Array(password.precomposedStringWithCanonicalMapping.utf8).map { Int8(bitPattern: $0) }
        var out = [UInt8](repeating: 0, count: 32)
        let status = salt.withUnsafeBytes { s in
            CCKeyDerivationPBKDF(CCPBKDFAlgorithm(kCCPBKDF2), bytes, bytes.count, s.bindMemory(to: UInt8.self).baseAddress, salt.count,
                                 CCPseudoRandomAlgorithm(kCCPRFHmacAlgSHA256), UInt32(iterations), &out, out.count)
        }
        precondition(status == kCCSuccess, "PBKDF2 failed: \(status)")
        return SyncPasswordKey(salt: salt, iterations: iterations, key: Data(out))
    }

    /// A new password gets a fresh random salt.
    static func newKey(_ password: String, iterations: Int) throws -> SyncPasswordKey {
        try validate(password)
        return derive(password, salt: SymmetricKey(size: .bits128).withUnsafeBytes { Data($0) }, iterations: iterations)
    }

    /// The file's content: the group's current recovery code (internal; never shown), sealed with AES-256-GCM.
    static func seal(code: String, with key: SyncPasswordKey) throws -> Data {
        let box = try AES.GCM.seal(Data(code.utf8), using: SymmetricKey(data: key.key), authenticating: aad)
        let encoder = JSONEncoder()
        encoder.outputFormatting = .sortedKeys
        return try encoder.encode(File(version: 1, kdf: "pbkdf2-sha256", iterations: key.iterations, salt: key.salt, sealed: box.combined!))
    }

    /// The file is hostile input: bounded size and round count, so it can't make a device spin.
    static func parse(_ data: Data) throws -> File {
        guard data.count <= 4096, let f = try? JSONDecoder().decode(File.self, from: data) else { throw SyncError.malformed("sync key file") }
        guard f.version == 1 else { throw SyncError.unsupportedVersion(UInt8(clamping: f.version)) }
        guard f.kdf == "pbkdf2-sha256", iterationRange.contains(f.iterations), (16...64).contains(f.salt.count), f.sealed.count >= 28 + 1 else {
            throw SyncError.malformed("sync key file")
        }
        return f
    }

    /// With a typed password: the group's code and the key to keep on this device.
    static func open(_ data: Data, password: String) throws -> (code: String, key: SyncPasswordKey) {
        let f = try parse(data)
        let key = derive(password, salt: f.salt, iterations: f.iterations)
        guard let code = open(f, key.key) else { throw SyncError.wrongPassword }
        return (code, key)
    }

    /// With the key this device kept: nil once the password was changed elsewhere (or the file doesn't open).
    static func open(_ data: Data, key: SyncPasswordKey) throws -> String? {
        let f = try parse(data)
        return f.salt == key.salt ? open(f, key.key) : nil
    }

    private static func open(_ f: File, _ key: Data) -> String? {
        guard let box = try? AES.GCM.SealedBox(combined: f.sealed),
              let plain = try? AES.GCM.open(box, using: SymmetricKey(data: key), authenticating: aad) else { return nil }
        return String(data: plain, encoding: .utf8)
    }

    // MARK: Operations (the caller saves the returned keyring)

    /// Setting up sync on this device. With a key file: joins with the password. Without one: starts a new group and
    /// writes its key file. `joined` tells which.
    public static func connect(_ storage: SyncKeyFileStorage & SyncTransport, existing: SyncKeyring?, password: String,
                               iterations: Int = defaultIterations) throws -> (keyring: SyncKeyring, joined: Bool) {
        if let data = try storage.readKeyFile() {
            let (code, key) = try open(data, password: password)
            return (try joining(existing, code: code, key: key), true)
        }
        // Device folders without a key file: a group from before sync passwords. Starting a new one would split it.
        guard try storage.deviceIDs().isEmpty else { throw SyncError.passwordNotSet }
        // shortcut: two devices starting on an empty location at the same moment both write a key file; the later one
        // wins and the other is asked for the password on its next run.
        var keyring = SyncKeyring.generate()
        let key = try newKey(password, iterations: iterations)
        keyring.password = key
        try storage.writeKeyFile(seal(code: keyring.recoveryCode, with: key))
        return (keyring, false)
    }

    /// After the password was changed on another device.
    public static func unlock(_ storage: SyncKeyFileStorage, existing: SyncKeyring?, password: String) throws -> SyncKeyring {
        guard let data = try storage.readKeyFile() else { throw SyncError.passwordNotSet }
        let (code, key) = try open(data, password: password)
        return try joining(existing, code: code, key: key)
    }

    /// A new password, also the way back from a forgotten one: any device that still syncs can set it. The group's key
    /// is replaced too, so a removed device, or one that only knew the old password, can't read new changes.
    public static func change(_ storage: SyncKeyFileStorage, keyring: SyncKeyring, to password: String,
                              iterations: Int = defaultIterations) throws -> SyncKeyring {
        var next = keyring.rotated()
        let key = try newKey(password, iterations: iterations)
        next.password = key
        try storage.writeKeyFile(seal(code: next.recoveryCode, with: key)) // before the caller saves: a failed write changes nothing
        return next
    }

    static func joining(_ existing: SyncKeyring?, code: String, key: SyncPasswordKey) throws -> SyncKeyring {
        // A key left from another group (sync was off) mustn't block joining this one.
        var keyring = try existing.flatMap { try? $0.adopting(recoveryCode: code) } ?? SyncKeyring(recoveryCode: code)
        keyring.password = key
        return keyring
    }
}
