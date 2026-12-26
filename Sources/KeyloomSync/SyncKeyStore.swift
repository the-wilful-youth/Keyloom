import Foundation
import Security

/// Where this device keeps its sync keyring. Tests use `InMemoryKeyStore`; the app uses `KeychainKeyStore`.
public protocol SyncKeyStore: AnyObject, Sendable {
    func load() throws -> SyncKeyring?
    func save(_ keyring: SyncKeyring) throws
    func delete() throws
}

public final class InMemoryKeyStore: SyncKeyStore, @unchecked Sendable { // state guarded by `lock`
    private let lock = NSLock()
    private var keyring: SyncKeyring?

    public init(_ keyring: SyncKeyring? = nil) { self.keyring = keyring }
    public func load() throws -> SyncKeyring? { lock.withLock { keyring } }
    public func save(_ keyring: SyncKeyring) throws { lock.withLock { self.keyring = keyring } }
    public func delete() throws { lock.withLock { keyring = nil } }
}

/// Generic password, service "com.keyloom.sync", in the login (file-based) keychain; never synchronised to iCloud
/// Keychain. `kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly` is set, but that keychain doesn't enforce "this device
/// only": the item moves with the login keychain on migration or restore (docs/user-guide/sync.md, "Keychain").
/// The keyring is stored as JSON in the item's data and is never logged.
public final class KeychainKeyStore: SyncKeyStore {
    public static let service = "com.keyloom.sync"
    public let account: String

    public init(account: String = "keyring") { self.account = account }

    private var query: [String: Any] {
        [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: Self.service, kSecAttrAccount as String: account]
    }

    public func load() throws -> SyncKeyring? {
        var q = query
        q[kSecReturnData as String] = true
        q[kSecMatchLimit as String] = kSecMatchLimitOne
        var item: CFTypeRef?
        let status = SecItemCopyMatching(q as CFDictionary, &item)
        if status == errSecItemNotFound { return nil }
        guard status == errSecSuccess, let data = item as? Data else { throw SyncError.keyStore(status) }
        do { return try JSONDecoder().decode(SyncKeyring.self, from: data) } catch { throw SyncError.malformed("stored keyring") }
    }

    public func save(_ keyring: SyncKeyring) throws {
        let attributes: [String: Any] = [kSecValueData as String: try JSONEncoder().encode(keyring),
                                         kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly]
        var status = SecItemUpdate(query as CFDictionary, attributes as CFDictionary)
        if status == errSecItemNotFound {
            status = SecItemAdd(query.merging(attributes) { $1 } as CFDictionary, nil)
        }
        guard status == errSecSuccess else { throw SyncError.keyStore(status) }
    }

    public func delete() throws {
        let status = SecItemDelete(query as CFDictionary)
        guard status == errSecSuccess || status == errSecItemNotFound else { throw SyncError.keyStore(status) }
    }
}
