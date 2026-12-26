import Foundation
import KeyloomCloud
import KeyloomStorage
import KeyloomSync

/// Sign-in sync glue (docs/development/cloud-sync.md): which providers this build offers, the Keychain credentials,
/// and the transport for a provider `sync.json`. One token provider per account is shared by every run and the poller,
/// so each sync doesn't spend a refresh.
public enum CloudSync {
    /// Test-isolated processes never read or write the real Keychain item.
    public static let credentials: CredentialStore = TestIsolation.isActive ? InMemoryCredentialStore() : KeychainCredentialStore()
    public static let pollInterval: TimeInterval = 30

    /// Providers with a client ID in this build's Info.plist.
    public static var providers: [CloudProvider] { CloudProvider.configured() }

    private static let lock = NSLock()
    nonisolated(unsafe) private static var tokenCache: [CloudProvider.Kind: AccessTokenProvider] = [:]

    /// Browser sign-in; keeps the fresh access token for the first sync.
    public static func signIn(_ provider: CloudProvider, open: @escaping @Sendable (URL) -> Void) async throws -> CloudCredentials {
        let (creds, tokens) = try await CloudSignIn.signIn(provider, store: credentials, open: open)
        lock.withLock { tokenCache[provider.kind] = tokens }
        return creds
    }

    public static func signOut(_ kind: CloudProvider.Kind) throws {
        _ = lock.withLock { tokenCache.removeValue(forKey: kind) }
        try CloudSignIn.signOut(kind, store: credentials)
    }

    public static func transport(for settings: SyncSettings, pollInterval: TimeInterval = CloudSync.pollInterval) throws -> SyncTransport {
        guard let raw = settings.provider, let kind = CloudProvider.Kind(rawValue: raw) else {
            throw SyncError.transport("unknown sync provider")
        }
        guard let provider = providers.first(where: { $0.kind == kind }) else {
            throw SyncError.transport("this build of Keyloom can't sign in to \(kind == .oneDrive ? "OneDrive" : "Google Drive")")
        }
        let http = URLSessionHTTPClient()
        let tokens = lock.withLock {
            if let t = tokenCache[kind] { return t }
            let t = AccessTokenProvider(provider: provider, store: credentials, http: http)
            tokenCache[kind] = t
            return t
        }
        let client = AuthorizedClient(http: http, tokens: tokens, provider: provider.displayName)
        switch kind {
        case .googleDrive: return GoogleDriveTransport(client: client, pollInterval: pollInterval)
        case .oneDrive: return OneDriveTransport(client: client, pollInterval: pollInterval)
        }
    }

    /// "Google Drive (a@example.com)" for Settings and the sidebar; nil for folder sync.
    public static func displayName(_ settings: SyncSettings) -> String? {
        guard let raw = settings.provider, let kind = CloudProvider.Kind(rawValue: raw) else { return nil }
        let name = kind == .oneDrive ? "OneDrive" : "Google Drive"
        return settings.account.map { "\(name) (\($0))" } ?? name
    }
}
