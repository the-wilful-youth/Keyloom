import Foundation
import KeyloomSync

/// The signed-in user's OneDrive App Folder (Microsoft Graph, scope Files.ReadWrite.AppFolder), laid out like FolderTransport:
///
///     approot:/keyloom-sync/v1/devices/<deviceID>/manifest.klsm
///     approot:/keyloom-sync/v1/devices/<deviceID>/bundles/<sequence>.klsb
///
/// Graph has no push without a public webhook endpoint, so watching polls the delta feed every `pollInterval` seconds.
public final class OneDriveTransport: SyncTransport, SyncKeyFileStorage, @unchecked Sendable {
    static let base = "https://graph.microsoft.com/v1.0/me/drive/special/approot"
    static let simpleUploadLimit = 4 << 20
    static let chunkBytes = 3_276_800 // Graph wants upload-session chunks in multiples of 320 KiB

    public let maxFileBytes: Int
    public let pollInterval: TimeInterval
    private let client: AuthorizedClient
    private let pollQueue = DispatchQueue(label: "com.keyloom.sync.onedrive-poll")
    private let lock = NSLock() // guards the watcher state below: sync calls and the timer run on different queues
    private var timer: DispatchSourceTimer?
    private var onChange: (() -> Void)?
    private var deltaLink: URL?

    public init(client: AuthorizedClient, pollInterval: TimeInterval = 30, maxFileBytes: Int = SyncLimits().maxEnvelopeBytes) {
        self.client = client; self.pollInterval = pollInterval; self.maxFileBytes = maxFileBytes
    }

    deinit { stopWatching() }

    // MARK: Paths

    private static let devicesPath = "keyloom-sync/v1/devices"

    private func devicePath(_ id: String) throws -> String {
        guard isValidSyncDeviceID(id) else { throw SyncError.invalidDeviceID(id) }
        return "\(Self.devicesPath)/\(id)"
    }

    private func bundlePath(_ id: String, _ seq: Int64) throws -> String { "\(try devicePath(id))/bundles/\(seq).klsb" }

    /// `approot:/<path>:<suffix>`, every segment percent-encoded.
    private func itemURL(_ path: String, _ suffix: String) -> URL {
        var unreserved = CharacterSet.alphanumerics
        unreserved.insert(charactersIn: "-._~")
        let encoded = path.split(separator: "/").map { $0.addingPercentEncoding(withAllowedCharacters: unreserved) ?? "" }
        return URL(string: "\(Self.base):/\(encoded.joined(separator: "/")):\(suffix)")!
    }

    /// Server-supplied links carry our bearer token, so only Graph itself is followed.
    static func graphURL(_ string: String) throws -> URL {
        guard let url = URL(string: string), url.scheme == "https", url.host == "graph.microsoft.com" else {
            throw SyncError.transport("OneDrive sent a link outside Microsoft Graph")
        }
        return url
    }

    // MARK: SyncTransport

    public func deviceIDs() throws -> [String] {
        try children(Self.devicesPath).filter { $0.folder != nil && isValidSyncDeviceID($0.name) }.map(\.name)
    }

    public func readManifest(deviceID: String) throws -> Data? { try read("\(try devicePath(deviceID))/manifest.klsm") }
    public func writeManifest(_ data: Data, deviceID: String) throws { try write(data, to: "\(try devicePath(deviceID))/manifest.klsm") }
    public func readBundle(deviceID: String, sequence: Int64) throws -> Data? { try read(bundlePath(deviceID, sequence)) }
    public func writeBundle(_ data: Data, deviceID: String, sequence: Int64) throws { try write(data, to: bundlePath(deviceID, sequence)) }

    public func readKeyFile() throws -> Data? { try read(Self.keyPath) }
    public func writeKeyFile(_ data: Data) throws { try write(data, to: Self.keyPath) }
    private static let keyPath = "keyloom-sync/v1/sync-key"

    public func bundleSequences(deviceID: String) throws -> [Int64] {
        // Strict "<positive integer>.klsb", as in FolderTransport: skips "5 (1).klsb" conflict copies and leading zeros.
        try children("\(try devicePath(deviceID))/bundles").compactMap { item in
            guard item.file != nil, item.name.hasSuffix(".klsb") else { return nil }
            let digits = item.name.dropLast(5)
            guard (1...18).contains(digits.count), digits.first != "0", digits.allSatisfy({ $0.isASCII && $0.isNumber }) else { return nil }
            return Int64(digits)
        }
    }

    // MARK: Files

    private struct Facet: Decodable {}
    private struct Item: Decodable { let name: String; let folder: Facet?; let file: Facet? }
    private struct Page<T: Decodable>: Decodable {
        let value: [T]
        let nextLink: String?, deltaLink: String?
        enum CodingKeys: String, CodingKey { case value, nextLink = "@odata.nextLink", deltaLink = "@odata.deltaLink" }
    }
    private struct AnyItem: Decodable {} // delta items: only their presence matters
    private struct UploadSession: Decodable { let uploadUrl: String }

    private func decode<T: Decodable>(_ type: T.Type, _ data: Data) throws -> T {
        do { return try JSONDecoder().decode(type, from: data) } catch { throw SyncError.transport("OneDrive sent an unexpected answer") }
    }

    /// A missing folder (404) lists as empty.
    private func children(_ path: String) throws -> [Item] {
        var url = itemURL(path, "/children?$select=name,folder,file&$top=200")
        var items: [Item] = []
        while true {
            let (data, response) = try client.send(URLRequest(url, method: "GET"), allowed: [404])
            if response.statusCode == 404 { return items }
            let page = try decode(Page<Item>.self, data)
            items += page.value
            guard let next = page.nextLink else { return items }
            url = try Self.graphURL(next)
        }
    }

    /// Graph answers 302 to a pre-authenticated download URL; URLSession follows it.
    private func read(_ path: String) throws -> Data? {
        let (data, response) = try client.send(URLRequest(itemURL(path, "/content"), method: "GET"), allowed: [404])
        if response.statusCode == 404 { return nil }
        guard data.count <= maxFileBytes else { throw SyncError.oversize }
        return data
    }

    /// PUT replaces the file atomically and creates missing folders; large files go through a resumable upload session.
    private func write(_ data: Data, to path: String) throws {
        guard data.count <= maxFileBytes else { throw SyncError.oversize }
        if data.count <= Self.simpleUploadLimit {
            _ = try client.send(URLRequest(itemURL(path, "/content"), method: "PUT", body: data, contentType: "application/octet-stream"))
            return
        }
        let body = Data(#"{"item":{"@microsoft.graph.conflictBehavior":"replace"}}"#.utf8)
        let (json, _) = try client.send(URLRequest(itemURL(path, "/createUploadSession"), method: "POST", body: body,
                                                   contentType: "application/json"))
        guard let uploadURL = URL(string: try decode(UploadSession.self, json).uploadUrl), uploadURL.scheme == "https" else {
            throw SyncError.transport("OneDrive sent an unusable upload link")
        }
        // shortcut: a failed upload is not cancelled (DELETE uploadUrl); Graph expires the session on its own.
        var offset = 0
        while offset < data.count {
            let end = min(offset + Self.chunkBytes, data.count)
            var request = URLRequest(uploadURL, method: "PUT", body: data.subdata(in: offset..<end))
            request.setValue("bytes \(offset)-\(end - 1)/\(data.count)", forHTTPHeaderField: "Content-Range")
            // The upload URL is pre-authenticated; Graph docs say an Authorization header here makes the upload fail.
            let (_, response) = try client.http.send(request)
            let expected: Set<Int> = end == data.count ? [200, 201] : [202]
            guard expected.contains(response.statusCode) else {
                throw SyncError.transport("\(client.provider) answered with HTTP status \(response.statusCode)")
            }
            offset = end
        }
    }

    // MARK: Watching

    /// Takes a delta cursor now (so only later changes count), then polls every `pollInterval` seconds on a private queue.
    public func startWatching(onChange: @escaping () -> Void) throws {
        stopWatching()
        let link = try? latestDeltaLink() // a failure here is retried on the first tick
        let t = DispatchSource.makeTimerSource(queue: pollQueue)
        t.schedule(deadline: .now() + pollInterval, repeating: pollInterval)
        t.setEventHandler { [weak self] in self?.pollOnce() }
        lock.withLock { self.onChange = onChange; deltaLink = link; timer = t }
        t.resume()
    }

    public func stopWatching() {
        let t = lock.withLock { () -> DispatchSourceTimer? in
            defer { timer = nil; onChange = nil; deltaLink = nil }
            return timer
        }
        t?.cancel()
    }

    private func latestDeltaLink() throws -> URL {
        let (data, _) = try client.send(URLRequest(URL(string: "\(Self.base)/delta?token=latest")!, method: "GET"))
        guard let link = try decode(Page<AnyItem>.self, data).deltaLink else { throw SyncError.transport("OneDrive sent no delta link") }
        return try Self.graphURL(link)
    }

    /// One poll: follows the delta pages and calls `onChange` if any item changed. Errors wait for the next tick.
    func pollOnce() {
        guard let state = lock.withLock({ self.onChange.map { ($0, deltaLink) } }) else { return }
        let (onChange, start) = state
        do {
            guard var url = start else {
                let link = try latestDeltaLink()
                lock.withLock { if self.onChange != nil { deltaLink = link } }
                return
            }
            var changed = false
            while true {
                let (data, response) = try client.send(URLRequest(url, method: "GET"), allowed: [410])
                if response.statusCode == 410 { // cursor expired: resync from now and let the engine do a full pass
                    lock.withLock { deltaLink = nil }
                    onChange()
                    return
                }
                let page = try decode(Page<AnyItem>.self, data)
                changed = changed || !page.value.isEmpty
                if let next = page.nextLink { url = try Self.graphURL(next); continue }
                guard let link = page.deltaLink else { throw SyncError.transport("OneDrive sent no delta link") }
                let newLink = try Self.graphURL(link)
                lock.withLock { if self.onChange != nil { deltaLink = newLink } }
                break
            }
            if changed { onChange() }
        } catch {} // offline, throttled or signed out: the next tick tries again
    }
}
