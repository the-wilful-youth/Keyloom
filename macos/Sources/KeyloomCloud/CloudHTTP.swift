import Foundation
import KeyloomSync

/// Sends one HTTP request and waits for the answer. Blocking on purpose: SyncTransport is synchronous and the engine
/// runs on its own background queue. Tests inject a fake; nothing here retries or logs bodies (they are ciphertext or
/// tokens).
public protocol HTTPClient: AnyObject, Sendable {
    func send(_ request: URLRequest) throws -> (Data, HTTPURLResponse)
}

public final class URLSessionHTTPClient: HTTPClient, @unchecked Sendable {
    private let session: URLSession
    public static let maxResponseBytes = 16 << 20 // above SyncLimits.maxEnvelopeBytes (8 MiB)

    public init(timeout: TimeInterval = 60) {
        let config = URLSessionConfiguration.ephemeral // no cookie or cache on disk
        config.timeoutIntervalForRequest = timeout
        config.httpCookieStorage = nil
        config.urlCache = nil
        session = URLSession(configuration: config)
    }

    public func send(_ request: URLRequest) throws -> (Data, HTTPURLResponse) {
        guard request.url?.scheme == "https" else { throw SyncError.transport("refusing a non-HTTPS request") }
        let done = DispatchSemaphore(value: 0)
        nonisolated(unsafe) var result: Result<(Data, HTTPURLResponse), Error> = .failure(URLError(.unknown))
        session.dataTask(with: request) { data, response, error in
            if let error { result = .failure(error) }
            else if let http = response as? HTTPURLResponse { result = .success((data ?? Data(), http)) }
            else { result = .failure(URLError(.badServerResponse)) }
            done.signal()
        }.resume()
        done.wait()
        let (data, http) = try result.get()
        guard data.count <= Self.maxResponseBytes else { throw SyncError.transport("the server sent an oversized response") }
        return (data, http)
    }
}

/// An HTTPClient that adds a fresh access token to every request and retries once with a new token on 401.
/// Status codes ≥ 400 other than the ones a transport handles itself (404) become `SyncError.transport`.
public final class AuthorizedClient: @unchecked Sendable {
    let http: HTTPClient
    let tokens: AccessTokenProvider
    let provider: String

    public init(http: HTTPClient, tokens: AccessTokenProvider, provider: String) {
        self.http = http; self.tokens = tokens; self.provider = provider
    }

    /// `allowed`: statuses returned to the caller instead of thrown (e.g. 404 for "no such file").
    public func send(_ request: URLRequest, allowed: Set<Int> = []) throws -> (Data, HTTPURLResponse) {
        var r = request
        r.setValue("Bearer \(try tokens.accessToken())", forHTTPHeaderField: "Authorization")
        var (data, response) = try http.send(r)
        if response.statusCode == 401 {
            r.setValue("Bearer \(try tokens.accessToken(forceRefresh: true))", forHTTPHeaderField: "Authorization")
            (data, response) = try http.send(r)
        }
        let status = response.statusCode
        if (200..<300).contains(status) || allowed.contains(status) { return (data, response) }
        switch status {
        case 401, 403: throw SyncError.transport("\(provider) refused access. Sign in again in Settings → Sync")
        case 429: throw SyncError.transport("\(provider) asked Keyloom to slow down; sync will retry later")
        case 507: throw SyncError.transport("your \(provider) storage is full")
        default: throw SyncError.transport("\(provider) answered with HTTP status \(status)")
        }
    }
}

extension URLRequest {
    init(_ url: URL, method: String, body: Data? = nil, contentType: String? = nil) {
        self.init(url: url)
        httpMethod = method
        httpBody = body
        if let contentType { setValue(contentType, forHTTPHeaderField: "Content-Type") }
    }
}

/// `application/x-www-form-urlencoded` body; RFC 3986 unreserved characters only, so `+` and `&` in values survive.
func formBody(_ fields: [(String, String)]) -> Data {
    var allowed = CharacterSet.alphanumerics
    allowed.insert(charactersIn: "-._~")
    func enc(_ s: String) -> String { s.addingPercentEncoding(withAllowedCharacters: allowed) ?? "" }
    return Data(fields.map { "\(enc($0.0))=\(enc($0.1))" }.joined(separator: "&").utf8)
}
