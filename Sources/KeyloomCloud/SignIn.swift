import Foundation
import KeyloomSync
import Network

/// Receives the OAuth redirect on http://127.0.0.1:<random port> (RFC 8252 §7.3). Listens on the loopback interface
/// only, answers each request with a short page, and accepts exactly one redirect whose `state` matches.
public final class LoopbackReceiver: @unchecked Sendable {
    private let queue = DispatchQueue(label: "com.keyloom.cloud.loopback")
    private var listener: NWListener?
    private var expectedState = ""
    private var waiting: CheckedContinuation<String, Error>?
    private var outcome: Result<String, Error>?

    public init() {}

    /// Starts listening and returns the redirect URI to register in the authorization request.
    public func start() async throws -> String {
        let params = NWParameters.tcp
        params.requiredLocalEndpoint = NWEndpoint.hostPort(host: "127.0.0.1", port: .any)
        params.acceptLocalOnly = true
        let listener = try NWListener(using: params)
        self.listener = listener
        listener.newConnectionHandler = { [weak self] c in self?.handle(c) }
        return try await withCheckedThrowingContinuation { (cont: CheckedContinuation<String, Error>) in
            nonisolated(unsafe) var resumed = false
            listener.stateUpdateHandler = { state in
                guard !resumed else { return }
                switch state {
                case .ready:
                    resumed = true
                    cont.resume(returning: "http://127.0.0.1:\(listener.port?.rawValue ?? 0)")
                case .failed(let e):
                    resumed = true
                    cont.resume(throwing: SyncError.transport("couldn't start the sign-in listener: \(e)"))
                default: break
                }
            }
            listener.start(queue: queue)
        }
    }

    /// Waits for the browser's redirect. Throws on a provider error (e.g. the user declined) or after `timeout`.
    public func code(state: String, timeout: TimeInterval = 300) async throws -> String {
        try await withCheckedThrowingContinuation { (cont: CheckedContinuation<String, Error>) in
            queue.async {
                self.expectedState = state
                if let outcome = self.outcome { cont.resume(with: outcome); return }
                self.waiting = cont
                self.queue.asyncAfter(deadline: .now() + timeout) {
                    self.finish(.failure(SyncError.transport("the sign-in timed out")))
                }
            }
        }
    }

    public func cancel() { queue.async { self.finish(.failure(CancellationError())) } }

    private func finish(_ r: Result<String, Error>) { // on queue
        guard outcome == nil else { return }
        outcome = r
        waiting?.resume(with: r)
        waiting = nil
        listener?.cancel()
    }

    private func handle(_ c: NWConnection) {
        c.start(queue: queue)
        c.receive(minimumIncompleteLength: 1, maximumLength: 16_384) { [weak self] data, _, _, _ in
            guard let self else { c.cancel(); return }
            let line = data.flatMap { String(data: $0, encoding: .utf8) }?.split(separator: "\r\n").first.map(String.init) ?? ""
            let parsed = Self.parse(requestLine: line)
            let page: String
            switch parsed {
            case .some(.code(let code, let state)) where state == self.expectedState && !self.expectedState.isEmpty:
                page = "Signed in. You can close this tab and return to Keyloom."
                self.finish(.success(code))
            case .some(.error(let e)):
                page = "Sign-in was not completed. You can close this tab."
                self.finish(.failure(SyncError.transport(e == "access_denied" ? "sign-in was cancelled" : "sign-in failed (\(e))")))
            default:
                page = "Keyloom is waiting for the sign-in." // favicon, a stray request or a wrong state: ignored
            }
            let body = "<!doctype html><meta charset=utf-8><title>Keyloom</title><p style=\"font:16px -apple-system;margin:3em\">\(page)</p>"
            let response = "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: \(body.utf8.count)\r\nConnection: close\r\n\r\n\(body)"
            c.send(content: Data(response.utf8), completion: .contentProcessed { _ in c.cancel() })
        }
    }

    enum Redirect: Equatable { case code(String, state: String), error(String) }

    /// "GET /?code=…&state=… HTTP/1.1" → the code and state, or the provider's `error`.
    static func parse(requestLine: String) -> Redirect? {
        let parts = requestLine.split(separator: " ")
        guard parts.count >= 2, parts[0] == "GET", let c = URLComponents(string: "http://127.0.0.1" + parts[1]) else { return nil }
        let items = Dictionary(c.queryItems?.compactMap { i in i.value.map { (i.name, $0) } } ?? [], uniquingKeysWith: { a, _ in a })
        if let e = items["error"] { return .error(e) }
        guard let code = items["code"], let state = items["state"] else { return nil }
        return .code(code, state: state)
    }
}

public enum CloudSignIn {
    /// Opens the provider's sign-in page in the browser (`open`), waits for the redirect, exchanges the code and saves
    /// the credentials. Returns them with a ready access token, so the first sync needs no extra refresh.
    public static func signIn(_ provider: CloudProvider, http: HTTPClient = URLSessionHTTPClient(),
                              store: CredentialStore, open: @Sendable (URL) -> Void) async throws -> (CloudCredentials, AccessTokenProvider) {
        let receiver = LoopbackReceiver()
        let redirect = try await receiver.start()
        let request = OAuthRequest(redirectURI: redirect)
        open(request.authorizeURL(for: provider))
        let code = try await withTaskCancellationHandler {
            try await receiver.code(state: request.state)
        } onCancel: { receiver.cancel() }
        let (creds, token, expires) = try await Task.detached { try OAuth.exchange(code: code, request: request, provider: provider, http: http) }.value
        try store.save(creds, for: provider.kind)
        return (creds, AccessTokenProvider(provider: provider, store: store, http: http, initial: (token, expires)))
    }

    /// Forgets this Mac's sign-in. The provider-side grant stays until the user removes it in their account settings
    /// (Google: myaccount.google.com/permissions; Microsoft: account.live.com/consent/Manage).
    public static func signOut(_ kind: CloudProvider.Kind, store: CredentialStore) throws { try store.delete(kind) }
}
