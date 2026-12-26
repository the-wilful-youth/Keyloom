import Foundation
import KeyloomSync

/// Keyloom's encrypted sync files in the user's Google Drive appDataFolder (scope drive.appdata: hidden, app-private).
/// Flat names, '.'-separated (device IDs allow only [A-Za-z0-9_-], so '.' can't be forged into one):
///
///     devices.<deviceID>.manifest.klsm
///     devices.<deviceID>.bundles.<sequence>.klsb
///
/// Drive allows duplicate names: the most recently modified file wins (ties: the greater id), so every Mac picks the same one.
/// No push without a public server, so `startWatching` polls the changes feed.
public final class GoogleDriveTransport: SyncTransport, SyncKeyFileStorage, @unchecked Sendable {
    public let pollInterval: TimeInterval
    public let maxFileBytes: Int
    private let client: AuthorizedClient
    private static let api = "https://www.googleapis.com/drive/v3"
    private static let uploadAPI = "https://www.googleapis.com/upload/drive/v3/files"

    private let lock = NSLock()
    private var cache: [String: String]? // name → file id from the last listing; guarded by `lock`

    private let queue = DispatchQueue(label: "com.keyloom.sync.drive-poll")
    private let queueKey = DispatchSpecificKey<Bool>()
    // Touched only on `queue`.
    private var timer: DispatchSourceTimer?
    private var onChange: (() -> Void)?
    private var pageToken: String?

    public init(client: AuthorizedClient, pollInterval: TimeInterval = 30, maxFileBytes: Int = SyncLimits().maxEnvelopeBytes) {
        self.client = client; self.pollInterval = pollInterval; self.maxFileBytes = maxFileBytes
        queue.setSpecific(key: queueKey, value: true)
    }

    deinit { stopWatching() }

    private func deviceName(_ id: String) throws -> String {
        guard isValidSyncDeviceID(id) else { throw SyncError.invalidDeviceID(id) }
        return "devices.\(id)."
    }

    /// Starts every sync run, so it takes the fresh listing the rest of the run reads from.
    public func deviceIDs() throws -> [String] {
        let ids = try refresh().keys.compactMap { name -> String? in
            let parts = name.split(separator: ".", omittingEmptySubsequences: false)
            guard parts.count >= 4, parts[0] == "devices", isValidSyncDeviceID(String(parts[1])) else { return nil }
            return String(parts[1])
        }
        return Array(Set(ids))
    }

    public func readManifest(deviceID: String) throws -> Data? { try read(deviceName(deviceID) + "manifest.klsm") }
    public func writeManifest(_ data: Data, deviceID: String) throws { try write(data, deviceName(deviceID) + "manifest.klsm") }
    public func readBundle(deviceID: String, sequence: Int64) throws -> Data? { try read(deviceName(deviceID) + "bundles.\(sequence).klsb") }
    public func writeBundle(_ data: Data, deviceID: String, sequence: Int64) throws {
        try write(data, deviceName(deviceID) + "bundles.\(sequence).klsb")
    }

    public func readKeyFile() throws -> Data? { try read(Self.keyName) }
    public func writeKeyFile(_ data: Data) throws { try write(data, Self.keyName) }
    private static let keyName = "sync-key" // not "devices.…", so deviceIDs() skips it

    public func bundleSequences(deviceID: String) throws -> [Int64] {
        let prefix = try deviceName(deviceID) + "bundles."
        // Strict "<positive integer>.klsb", like FolderTransport: skips "3 (1).klsb"-style copies and leading zeros.
        return try names().keys.compactMap { name in
            guard name.hasPrefix(prefix), name.hasSuffix(".klsb") else { return nil }
            let digits = name.dropFirst(prefix.count).dropLast(5)
            guard (1...18).contains(digits.count), digits.first != "0", digits.allSatisfy({ $0.isASCII && $0.isNumber }) else { return nil }
            return Int64(digits)
        }
    }

    // MARK: Files

    private func names() throws -> [String: String] {
        if let cached = lock.withLock({ cache }) { return cached }
        return try refresh()
    }

    // shortcut: a full appDataFolder listing per sync run, O(files); upgrade to the changes feed or per-device `name contains` queries if folders grow large.
    private func refresh() throws -> [String: String] {
        var best: [String: DriveFile] = [:]
        var token: String?
        repeat {
            var query = [("spaces", "appDataFolder"), ("fields", "nextPageToken,files(id,name,modifiedTime)"), ("pageSize", "1000")]
            if let token { query.append(("pageToken", token)) }
            let page = try decode(FileList.self, client.send(URLRequest(url("\(Self.api)/files", query), method: "GET")).0)
            for file in page.files ?? [] where best[file.name].map({ file.isNewer(than: $0) }) ?? true { best[file.name] = file }
            token = page.nextPageToken
        } while token != nil
        let ids = best.mapValues(\.id)
        lock.withLock { cache = ids }
        return ids
    }

    private func forget(_ name: String) { lock.withLock { cache?[name] = nil } }

    private func read(_ name: String) throws -> Data? {
        guard let id = try names()[name] else { return nil }
        let (data, response) = try client.send(URLRequest(url("\(Self.api)/files/\(pathComponent(id))", [("alt", "media")]), method: "GET"),
                                               allowed: [404])
        if response.statusCode == 404 { forget(name); return nil }
        guard data.count <= maxFileBytes else { throw SyncError.oversize }
        return data
    }

    /// Resumable uploads for creates and updates alike: one path for every size up to 8 MiB (simple and multipart uploads
    /// are documented for ≤ 5 MB only), at the cost of one extra request per write.
    private func write(_ data: Data, _ name: String) throws {
        guard data.count <= maxFileBytes else { throw SyncError.oversize }
        if let id = try names()[name] {
            let session = URLRequest(url("\(Self.uploadAPI)/\(pathComponent(id))", [("uploadType", "resumable")]), method: "PATCH")
            if try upload(data, session: session) != nil { return }
            forget(name) // deleted behind our back: create it again
        }
        let metadata = try JSONSerialization.data(withJSONObject: ["name": name, "parents": ["appDataFolder"]])
        let session = URLRequest(url(Self.uploadAPI, [("uploadType", "resumable")]), method: "POST", body: metadata,
                                 contentType: "application/json; charset=UTF-8")
        guard let id = try upload(data, session: session) else { throw SyncError.transport("Google Drive refused to create \(name)") }
        lock.withLock { cache?[name] = id }
    }

    /// Opens a resumable session, then sends the bytes in one PUT. Returns the file id, or nil when the file is gone (404).
    private func upload(_ data: Data, session: URLRequest) throws -> String? {
        var start = session
        start.setValue("application/octet-stream", forHTTPHeaderField: "X-Upload-Content-Type")
        start.setValue(String(data.count), forHTTPHeaderField: "X-Upload-Content-Length")
        let (_, response) = try client.send(start, allowed: [404])
        if response.statusCode == 404 { return nil }
        // The PUT carries our bearer token: only ever send it to Google.
        guard let location = response.value(forHTTPHeaderField: "Location").flatMap(URL.init(string:)), location.scheme == "https",
              let host = location.host, host == "googleapis.com" || host.hasSuffix(".googleapis.com")
        else { throw SyncError.transport("Google Drive didn't return a valid upload location") }
        let (body, _) = try client.send(URLRequest(location, method: "PUT", body: data, contentType: "application/octet-stream"))
        return try decode(Created.self, body).id
    }

    // MARK: Watching

    /// Polls the appDataFolder changes feed every `pollInterval` on a private queue; replaces any previous watcher.
    public func startWatching(onChange: @escaping () -> Void) throws {
        onQueue {
            self.timer?.cancel()
            self.onChange = onChange
            self.pageToken = nil
            let timer = DispatchSource.makeTimerSource(queue: queue)
            timer.schedule(deadline: .now() + pollInterval, repeating: pollInterval)
            timer.setEventHandler { [weak self] in self?.poll() }
            self.timer = timer
            timer.resume()
            queue.async { [weak self] in self?.poll() } // fetch the start token now, not one interval later
        }
    }

    public func stopWatching() {
        onQueue {
            self.timer?.cancel()
            self.timer = nil
            self.onChange = nil
        }
    }

    /// One poll tick, synchronously; tests drive this instead of waiting for the timer.
    func pollOnce() { onQueue { self.poll() } }

    private func onQueue(_ work: () -> Void) {
        if DispatchQueue.getSpecific(key: queueKey) == true { work() } else { queue.sync(execute: work) }
    }

    private func poll() {
        guard let onChange else { return }
        do {
            guard let token = pageToken else {
                let start = try client.send(URLRequest(url("\(Self.api)/changes/startPageToken", []), method: "GET")).0
                pageToken = try decode(StartToken.self, start).startPageToken
                return
            }
            let query = [("pageToken", token), ("spaces", "appDataFolder"), ("fields", "newStartPageToken,nextPageToken,changes(fileId)")]
            let (data, response) = try client.send(URLRequest(url("\(Self.api)/changes", query), method: "GET"), allowed: [400, 404, 410])
            guard (200..<300).contains(response.statusCode) else {
                pageToken = nil // token rejected: start over and sync once to cover the gap
                onChange()
                return
            }
            let page = try decode(Changes.self, data)
            pageToken = page.newStartPageToken ?? page.nextPageToken ?? token // the rest of a long feed comes next tick
            if !(page.changes ?? []).isEmpty { onChange() }
        } catch {
            // Offline or throttled: try again next tick; the sync run reports errors.
        }
    }

    // MARK: Wire format

    private struct DriveFile: Decodable {
        let id: String, name: String, modifiedTime: String?
        // RFC 3339 UTC timestamps from one server compare correctly as strings.
        func isNewer(than other: DriveFile) -> Bool { (modifiedTime ?? "", id) > (other.modifiedTime ?? "", other.id) }
    }
    private struct FileList: Decodable { let files: [DriveFile]?, nextPageToken: String? }
    private struct Created: Decodable { let id: String }
    private struct StartToken: Decodable { let startPageToken: String }
    private struct Change: Decodable { let fileId: String? }
    private struct Changes: Decodable { let changes: [Change]?, newStartPageToken: String?, nextPageToken: String? }

    private func decode<T: Decodable>(_ type: T.Type, _ data: Data) throws -> T {
        do { return try JSONDecoder().decode(type, from: data) } catch { throw SyncError.transport("Google Drive sent an unexpected answer") }
    }

    private func url(_ base: String, _ query: [(String, String)]) -> URL {
        URL(string: query.isEmpty ? base : base + "?" + String(decoding: formBody(query), as: UTF8.self))!
    }

    private func pathComponent(_ id: String) -> String { id.addingPercentEncoding(withAllowedCharacters: .alphanumerics) ?? id }
}
