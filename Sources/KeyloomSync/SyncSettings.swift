import Foundation
import KeyloomCore
import KeyloomStorage

/// Sync configuration, stored next to the database as `sync.json` (0600). Same file and format as `keyloom sync`
/// (the app's SyncCoordinator and `keyloom sync` both use this type), so they share one setup. The key lives in the Keychain.
public struct SyncSettings: Codable, Equatable, Sendable {
    public var folder: String
    public var enabled: Bool
    public var lastAttempt: Date?
    public var lastSuccess: Date?
    public var lastError: String?

    public init(folder: String, enabled: Bool, lastAttempt: Date? = nil, lastSuccess: Date? = nil, lastError: String? = nil) {
        self.folder = folder; self.enabled = enabled; self.lastAttempt = lastAttempt; self.lastSuccess = lastSuccess; self.lastError = lastError
    }

    public static func url(forStore storeURL: URL) -> URL { storeURL.deletingLastPathComponent().appendingPathComponent("sync.json") }

    /// nil when sync was never set up. Throws for an unreadable or oversized file.
    public static func load(storeURL: URL) throws -> SyncSettings? {
        let url = url(forStore: storeURL)
        guard FileManager.default.fileExists(atPath: url.path) else { return nil }
        let d = JSONDecoder(); d.dateDecodingStrategy = .iso8601
        guard let data = try? Data(contentsOf: url), data.count <= 65_536, let s = try? d.decode(SyncSettings.self, from: data) else {
            throw ValidationError("\(url.path) is unreadable; disable sync and set it up again")
        }
        return s
    }

    public func save(storeURL: URL) throws {
        let e = JSONEncoder(); e.dateEncodingStrategy = .iso8601; e.outputFormatting = [.prettyPrinted, .sortedKeys]
        try OwnerOnlyFile.write(try e.encode(self), to: Self.url(forStore: storeURL))
    }
}
