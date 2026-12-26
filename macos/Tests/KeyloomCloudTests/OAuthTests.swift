import Foundation
@testable import KeyloomCloud
import KeyloomSync
import Testing

struct OAuthTests {
    /// RFC 7636 appendix B test vector.
    @Test func pkceChallengeMatchesTheRFCExample() {
        let r = OAuthRequest(verifier: "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk", state: "s", redirectURI: "http://127.0.0.1:1")
        #expect(r.challenge == "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM")
    }

    @Test func freshRequestsUseRandomURLSafeValues() {
        let a = OAuthRequest(redirectURI: "x"), b = OAuthRequest(redirectURI: "x")
        #expect(a.verifier != b.verifier && a.state != b.state)
        #expect(a.verifier.count >= 43) // RFC 7636: 43–128 characters
        #expect(a.verifier.allSatisfy { $0.isLetter || $0.isNumber || $0 == "-" || $0 == "_" })
    }

    @Test func authorizeURLCarriesPKCEScopesAndState() throws {
        let r = OAuthRequest(verifier: "v", state: "st+ate", redirectURI: "http://127.0.0.1:5555")
        let url = r.authorizeURL(for: .google(clientID: "cid", clientSecret: "sec"))
        let items = Dictionary(uniqueKeysWithValues: try #require(URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems).map { ($0.name, $0.value ?? "") })
        #expect(url.host == "accounts.google.com")
        #expect(items["client_id"] == "cid" && items["redirect_uri"] == "http://127.0.0.1:5555")
        #expect(items["code_challenge_method"] == "S256" && items["code_challenge"] == r.challenge)
        #expect(items["scope"]?.contains("drive.appdata") == true && items["access_type"] == "offline")
        #expect(items["state"] == "st+ate") // "+" encoded, not read as a space
        #expect(url.absoluteString.contains("client_secret") == false) // never in the browser URL
    }

    @Test func exchangeSavesTheRefreshTokenAndEmail() throws {
        // {"email":"a@example.com"} as an unsigned JWT payload.
        let idToken = "e30." + OAuthRequest.base64URL(Data(#"{"email":"a@example.com"}"#.utf8)) + ".sig"
        let http = FakeHTTP { _ in FakeHTTP.json(["access_token": "at", "expires_in": 3599, "refresh_token": "rt", "id_token": idToken]) }
        let request = OAuthRequest(verifier: "v", state: "s", redirectURI: "http://127.0.0.1:1")
        let (creds, token, _) = try OAuth.exchange(code: "c", request: request, provider: .microsoft(clientID: "m"), http: http)
        #expect(creds == CloudCredentials(refreshToken: "rt", account: "a@example.com") && token == "at")
        let body = String(decoding: try #require(http.requests.first?.httpBody), as: UTF8.self)
        #expect(body.contains("code_verifier=v") && body.contains("grant_type=authorization_code") && !body.contains("client_secret"))
    }

    @Test func exchangeWithoutARefreshTokenFails() {
        let http = FakeHTTP { _ in FakeHTTP.json(["access_token": "at"]) }
        #expect(throws: SyncError.self) {
            try OAuth.exchange(code: "c", request: OAuthRequest(redirectURI: "x"), provider: .google(clientID: "g", clientSecret: nil), http: http)
        }
    }

    @Test func accessTokensRefreshWhenExpiredAndKeepRotatedRefreshTokens() throws {
        let store = InMemoryCredentialStore()
        try store.save(CloudCredentials(refreshToken: "old", account: "a"), for: .oneDrive)
        nonisolated(unsafe) var issued = 0
        let http = FakeHTTP { _ in issued += 1; return FakeHTTP.json(["access_token": "at\(issued)", "expires_in": 3600, "refresh_token": "new"]) }
        let tokens = AccessTokenProvider(provider: .microsoft(clientID: "m"), store: store, http: http, initial: ("stale", Date().addingTimeInterval(30)))
        #expect(try tokens.accessToken() == "at1")   // < 60 s left: refreshed
        #expect(try tokens.accessToken() == "at1")   // cached
        #expect(try store.load(.oneDrive)?.refreshToken == "new") // Microsoft rotation kept
        #expect(try tokens.accessToken(forceRefresh: true) == "at2")
    }

    @Test func revokedSignInAsksToSignInAgain() throws {
        let store = InMemoryCredentialStore()
        try store.save(CloudCredentials(refreshToken: "rt", account: "a"), for: .googleDrive)
        let tokens = AccessTokenProvider(provider: .google(clientID: "g", clientSecret: nil), store: store,
                                         http: FakeHTTP { _ in FakeHTTP.json(["error": "invalid_grant"], status: 400) })
        #expect(throws: SyncError.transport("the sign-in has expired or was revoked. Sign in again in Settings → Sync")) { try tokens.accessToken() }
    }

    @Test func authorizedClientRetriesOnceWithAFreshTokenOn401() throws {
        let store = InMemoryCredentialStore()
        try store.save(CloudCredentials(refreshToken: "rt", account: "a"), for: .googleDrive)
        let http = FakeHTTP { r in
            if r.url?.host == "oauth2.googleapis.com" { return FakeHTTP.json(["access_token": "fresh", "expires_in": 3600]) }
            return r.value(forHTTPHeaderField: "Authorization") == "Bearer fresh" ? FakeHTTP.Reply(status: 200) : FakeHTTP.Reply(status: 401)
        }
        let provider = CloudProvider.google(clientID: "g", clientSecret: nil)
        let client = AuthorizedClient(http: http, tokens: AccessTokenProvider(provider: provider, store: store, http: http, initial: ("old", .distantFuture)),
                                      provider: "Google Drive")
        let (_, response) = try client.send(URLRequest(URL(string: "https://www.googleapis.com/x")!, method: "GET"))
        #expect(response.statusCode == 200)
    }

    @Test func redirectLinesParse() {
        #expect(LoopbackReceiver.parse(requestLine: "GET /?code=abc&state=xyz HTTP/1.1") == .code("abc", state: "xyz"))
        #expect(LoopbackReceiver.parse(requestLine: "GET /?error=access_denied&state=xyz HTTP/1.1") == .error("access_denied"))
        #expect(LoopbackReceiver.parse(requestLine: "GET /favicon.ico HTTP/1.1") == nil)
        #expect(LoopbackReceiver.parse(requestLine: "POST /?code=a&state=b HTTP/1.1") == nil)
    }

    /// Real listener on 127.0.0.1: a wrong state is ignored, the matching redirect delivers the code.
    @Test func loopbackReceiverDeliversTheMatchingCode() async throws {
        let receiver = LoopbackReceiver()
        let redirect = try await receiver.start()
        #expect(redirect.hasPrefix("http://127.0.0.1:"))
        async let code = receiver.code(state: "good", timeout: 10)
        try await Task.sleep(nanoseconds: 50_000_000)
        _ = try? await URLSession.shared.data(from: URL(string: redirect + "/?code=evil&state=bad")!)
        _ = try await URLSession.shared.data(from: URL(string: redirect + "/?code=abc&state=good")!)
        #expect(try await code == "abc")
    }
}

