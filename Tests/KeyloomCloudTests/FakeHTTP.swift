import Foundation
@testable import KeyloomCloud

/// Records requests and answers them with a handler. Shared by the transport and OAuth tests; never touches the network.
final class FakeHTTP: HTTPClient, @unchecked Sendable {
    struct Reply { var status = 200; var body = Data(); var headers: [String: String] = [:] }
    private let lock = NSLock()
    private(set) var requests: [URLRequest] = []
    var handler: (URLRequest) -> Reply

    init(_ handler: @escaping (URLRequest) -> Reply = { _ in Reply() }) { self.handler = handler }

    func send(_ request: URLRequest) throws -> (Data, HTTPURLResponse) {
        lock.withLock { requests.append(request) }
        let r = handler(request)
        let response = HTTPURLResponse(url: request.url!, statusCode: r.status, httpVersion: "HTTP/1.1", headerFields: r.headers)!
        return (r.body, response)
    }

    static func json(_ object: Any, status: Int = 200) -> Reply {
        Reply(status: status, body: try! JSONSerialization.data(withJSONObject: object), headers: ["Content-Type": "application/json"])
    }
}

/// An AuthorizedClient whose token never expires, for transport tests.
func fakeAuthorized(_ http: FakeHTTP, provider: CloudProvider = .google(clientID: "test", clientSecret: nil)) -> AuthorizedClient {
    let tokens = AccessTokenProvider(provider: provider, store: InMemoryCredentialStore(), http: http,
                                     initial: ("test-token", Date.distantFuture))
    return AuthorizedClient(http: http, tokens: tokens, provider: provider.displayName)
}
