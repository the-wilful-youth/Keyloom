import CryptoKit
import Foundation
import KeyloomSync
import Security

/// A sign-in provider: OAuth 2.0 authorization code with PKCE and a loopback redirect (RFC 8252), the flow both
/// Google ("Desktop app" client) and Microsoft ("public client") document for native apps. Scopes reach only an
/// app-private folder: Google's `drive.appdata`, Microsoft's `Files.ReadWrite.AppFolder`.
public struct CloudProvider: Equatable, Sendable {
    public enum Kind: String, Codable, Sendable, CaseIterable { case googleDrive, oneDrive }

    public let kind: Kind
    public let displayName: String
    public let authorizeURL: URL
    public let tokenURL: URL
    public let clientID: String
    /// Google issues one to desktop clients; it is not confidential in an installed app (Google's own guidance). nil for Microsoft.
    public let clientSecret: String?
    public let scopes: [String]
    let extraAuthorizeParameters: [(String, String)]

    public static func == (a: CloudProvider, b: CloudProvider) -> Bool { a.kind == b.kind && a.clientID == b.clientID }

    /// Info.plist keys holding the maintainer's registered client IDs. Empty or missing: sign-in isn't offered.
    public static let googleClientIDKey = "KeyloomGoogleClientID", googleClientSecretKey = "KeyloomGoogleClientSecret"
    public static let microsoftClientIDKey = "KeyloomMicrosoftClientID"

    public static func google(clientID: String, clientSecret: String?) -> CloudProvider {
        CloudProvider(kind: .googleDrive, displayName: "Google Drive",
                      authorizeURL: URL(string: "https://accounts.google.com/o/oauth2/v2/auth")!,
                      tokenURL: URL(string: "https://oauth2.googleapis.com/token")!,
                      clientID: clientID, clientSecret: clientSecret,
                      scopes: ["openid", "email", "https://www.googleapis.com/auth/drive.appdata"],
                      // offline + consent: Google returns a refresh token only then.
                      extraAuthorizeParameters: [("access_type", "offline"), ("prompt", "consent")])
    }

    public static func microsoft(clientID: String) -> CloudProvider {
        CloudProvider(kind: .oneDrive, displayName: "OneDrive",
                      authorizeURL: URL(string: "https://login.microsoftonline.com/common/oauth2/v2.0/authorize")!,
                      tokenURL: URL(string: "https://login.microsoftonline.com/common/oauth2/v2.0/token")!,
                      clientID: clientID, clientSecret: nil,
                      scopes: ["offline_access", "openid", "email", "Files.ReadWrite.AppFolder"],
                      extraAuthorizeParameters: [("response_mode", "query"), ("prompt", "select_account")])
    }

    /// The providers this build is configured for (client IDs in Info.plist).
    public static func configured(in bundle: Bundle = .main) -> [CloudProvider] {
        func value(_ key: String) -> String? {
            (bundle.object(forInfoDictionaryKey: key) as? String).map { $0.trimmingCharacters(in: .whitespaces) }.flatMap { $0.isEmpty ? nil : $0 }
        }
        var found: [CloudProvider] = []
        if let id = value(googleClientIDKey) { found.append(.google(clientID: id, clientSecret: value(googleClientSecretKey))) }
        if let id = value(microsoftClientIDKey) { found.append(.microsoft(clientID: id)) }
        return found
    }
}

/// What a sign-in returns and what the Keychain keeps. The access token is never stored.
public struct CloudCredentials: Codable, Equatable, Sendable {
    public var refreshToken: String
    /// The account's email (from the ID token), shown in Settings. Display only, never used for access decisions.
    public var account: String
}

struct TokenResponse: Decodable {
    let access_token: String
    let expires_in: Double?
    let refresh_token: String?
    let id_token: String?
}

/// PKCE (RFC 7636, S256) and state for one sign-in attempt.
public struct OAuthRequest: Sendable {
    public let verifier: String
    public let state: String
    public let redirectURI: String

    public init(redirectURI: String) {
        self.init(verifier: Self.randomURLSafe(32), state: Self.randomURLSafe(16), redirectURI: redirectURI)
    }

    /// Fixed values, for the RFC 7636 test vector.
    init(verifier: String, state: String, redirectURI: String) {
        self.verifier = verifier; self.state = state; self.redirectURI = redirectURI
    }

    public var challenge: String { Self.base64URL(Data(SHA256.hash(data: Data(verifier.utf8)))) }

    public func authorizeURL(for p: CloudProvider) -> URL {
        var c = URLComponents(url: p.authorizeURL, resolvingAgainstBaseURL: false)!
        c.queryItems = ([("client_id", p.clientID), ("redirect_uri", redirectURI), ("response_type", "code"),
                         ("scope", p.scopes.joined(separator: " ")), ("code_challenge", challenge),
                         ("code_challenge_method", "S256"), ("state", state)] + p.extraAuthorizeParameters)
            .map { URLQueryItem(name: $0.0, value: $0.1) }
        // URLComponents leaves "+" unescaped, which servers read as a space.
        c.percentEncodedQuery = c.percentEncodedQuery?.replacingOccurrences(of: "+", with: "%2B")
        return c.url!
    }

    static func randomURLSafe(_ bytes: Int) -> String {
        var buffer = [UInt8](repeating: 0, count: bytes)
        precondition(SecRandomCopyBytes(kSecRandomDefault, bytes, &buffer) == errSecSuccess)
        return base64URL(Data(buffer))
    }

    static func base64URL(_ data: Data) -> String {
        data.base64EncodedString().replacingOccurrences(of: "+", with: "-").replacingOccurrences(of: "/", with: "_")
            .replacingOccurrences(of: "=", with: "")
    }
}

public enum OAuth {
    /// Exchanges the authorization code. Throws unless the provider returned a refresh token.
    public static func exchange(code: String, request: OAuthRequest, provider p: CloudProvider,
                                http: HTTPClient) throws -> (CloudCredentials, accessToken: String, expires: Date) {
        var fields = [("client_id", p.clientID), ("code", code), ("code_verifier", request.verifier),
                      ("grant_type", "authorization_code"), ("redirect_uri", request.redirectURI)]
        if let secret = p.clientSecret { fields.append(("client_secret", secret)) }
        if p.kind == .oneDrive { fields.append(("scope", p.scopes.joined(separator: " "))) }
        let t = try post(fields, to: p.tokenURL, http: http)
        guard let refresh = t.refresh_token else { throw SyncError.transport("\(p.displayName) didn't grant offline access") }
        let account = t.id_token.flatMap(email(fromIDToken:)) ?? p.displayName
        return (CloudCredentials(refreshToken: refresh, account: account), t.access_token,
                Date().addingTimeInterval(t.expires_in ?? 3600))
    }

    /// A fresh access token; Microsoft may also rotate the refresh token (returned when it does).
    public static func refresh(_ refreshToken: String, provider p: CloudProvider,
                               http: HTTPClient) throws -> (accessToken: String, expires: Date, newRefreshToken: String?) {
        var fields = [("client_id", p.clientID), ("grant_type", "refresh_token"), ("refresh_token", refreshToken)]
        if let secret = p.clientSecret { fields.append(("client_secret", secret)) }
        if p.kind == .oneDrive { fields.append(("scope", p.scopes.joined(separator: " "))) }
        let t = try post(fields, to: p.tokenURL, http: http)
        return (t.access_token, Date().addingTimeInterval(t.expires_in ?? 3600), t.refresh_token)
    }

    static func post(_ fields: [(String, String)], to url: URL, http: HTTPClient) throws -> TokenResponse {
        let request = URLRequest(url, method: "POST", body: formBody(fields), contentType: "application/x-www-form-urlencoded")
        let (data, response) = try http.send(request)
        switch response.statusCode {
        case 200: break
        case 400, 401: throw SyncError.transport("the sign-in has expired or was revoked. Sign in again in Settings → Sync")
        default: throw SyncError.transport("sign-in failed with HTTP status \(response.statusCode)")
        }
        guard let t = try? JSONDecoder().decode(TokenResponse.self, from: data), !t.access_token.isEmpty else {
            throw SyncError.transport("the sign-in answer couldn't be read")
        }
        return t
    }

    /// The `email` (Google, Microsoft) or `preferred_username` (Microsoft work accounts) claim. The ID token arrives
    /// over TLS straight from the token endpoint and is used for display only, so its signature isn't checked.
    static func email(fromIDToken token: String) -> String? {
        let parts = token.split(separator: ".")
        guard parts.count >= 2 else { return nil }
        var b64 = parts[1].replacingOccurrences(of: "-", with: "+").replacingOccurrences(of: "_", with: "/")
        b64 += String(repeating: "=", count: (4 - b64.count % 4) % 4)
        guard let data = Data(base64Encoded: b64),
              let claims = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else { return nil }
        return (claims["email"] as? String) ?? (claims["preferred_username"] as? String)
    }
}

/// Where sign-in credentials live. The app uses the Keychain; tests use memory.
public protocol CredentialStore: AnyObject, Sendable {
    func load(_ kind: CloudProvider.Kind) throws -> CloudCredentials?
    func save(_ credentials: CloudCredentials, for kind: CloudProvider.Kind) throws
    func delete(_ kind: CloudProvider.Kind) throws
}

public final class InMemoryCredentialStore: CredentialStore, @unchecked Sendable {
    private let lock = NSLock()
    private var items: [CloudProvider.Kind: CloudCredentials] = [:]
    public init() {}
    public func load(_ kind: CloudProvider.Kind) throws -> CloudCredentials? { lock.withLock { items[kind] } }
    public func save(_ c: CloudCredentials, for kind: CloudProvider.Kind) throws { lock.withLock { items[kind] = c } }
    public func delete(_ kind: CloudProvider.Kind) throws { _ = lock.withLock { items.removeValue(forKey: kind) } }
}

/// Generic password, service "com.keyloom.cloud", account = provider kind; same accessibility as the sync keyring.
public final class KeychainCredentialStore: CredentialStore, @unchecked Sendable {
    public static let service = "com.keyloom.cloud"
    public init() {}

    private func query(_ kind: CloudProvider.Kind) -> [String: Any] {
        [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: Self.service, kSecAttrAccount as String: kind.rawValue]
    }

    public func load(_ kind: CloudProvider.Kind) throws -> CloudCredentials? {
        var q = query(kind)
        q[kSecReturnData as String] = true
        q[kSecMatchLimit as String] = kSecMatchLimitOne
        var item: CFTypeRef?
        let status = SecItemCopyMatching(q as CFDictionary, &item)
        if status == errSecItemNotFound { return nil }
        guard status == errSecSuccess, let data = item as? Data else { throw SyncError.keyStore(status) }
        guard let c = try? JSONDecoder().decode(CloudCredentials.self, from: data) else { throw SyncError.malformed("stored sign-in") }
        return c
    }

    public func save(_ c: CloudCredentials, for kind: CloudProvider.Kind) throws {
        let data = try JSONEncoder().encode(c)
        let attributes: [String: Any] = [kSecValueData as String: data,
                                         kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly]
        var status = SecItemUpdate(query(kind) as CFDictionary, attributes as CFDictionary)
        if status == errSecItemNotFound {
            status = SecItemAdd(query(kind).merging(attributes) { $1 } as CFDictionary, nil)
        }
        guard status == errSecSuccess else { throw SyncError.keyStore(status) }
    }

    public func delete(_ kind: CloudProvider.Kind) throws {
        let status = SecItemDelete(query(kind) as CFDictionary)
        guard status == errSecSuccess || status == errSecItemNotFound else { throw SyncError.keyStore(status) }
    }
}

/// Hands out access tokens, refreshing from the stored refresh token when the current one is (nearly) expired.
/// Thread-safe; the access token lives in memory only.
public final class AccessTokenProvider: @unchecked Sendable {
    let provider: CloudProvider
    let store: CredentialStore
    let http: HTTPClient
    let now: @Sendable () -> Date
    private let lock = NSLock()
    private var current: (token: String, expires: Date)?

    public init(provider: CloudProvider, store: CredentialStore, http: HTTPClient,
                initial: (String, Date)? = nil, now: @escaping @Sendable () -> Date = { Date() }) {
        self.provider = provider; self.store = store; self.http = http; self.now = now
        current = initial.map { ($0.0, $0.1) }
    }

    public func accessToken(forceRefresh: Bool = false) throws -> String {
        try lock.withLock {
            if !forceRefresh, let c = current, c.expires.timeIntervalSince(now()) > 60 { return c.token }
            guard var creds = try store.load(provider.kind) else {
                throw SyncError.transport("not signed in to \(provider.displayName). Sign in again in Settings → Sync")
            }
            let r = try OAuth.refresh(creds.refreshToken, provider: provider, http: http)
            if let rotated = r.newRefreshToken, rotated != creds.refreshToken {
                creds.refreshToken = rotated
                try store.save(creds, for: provider.kind)
            }
            current = (r.accessToken, r.expires)
            return r.accessToken
        }
    }
}
