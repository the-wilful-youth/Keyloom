import Foundation
import Testing
@testable import KeyloomCloud
import KeyloomSync

/// An in-memory OneDrive App Folder answering the Graph calls OneDriveTransport makes. Never touches the network.
private final class FakeOneDrive: @unchecked Sendable {
    static let base = "https://graph.microsoft.com/v1.0/me/drive/special/approot:/"
    private let lock = NSLock()
    var files: [String: Data] = [:] // path under the app folder → bytes
    var pageSize = 200
    var uploads: [String: Data] = [:] // upload id → bytes received so far
    var chunkRequests: [URLRequest] = []

    func handle(_ r: URLRequest) -> FakeHTTP.Reply { lock.withLock { answer(r) } }

    private func answer(_ r: URLRequest) -> FakeHTTP.Reply {
        let url = r.url!.absoluteString
        if url.hasPrefix("https://upload.example.com/") { return chunk(r, id: r.url!.lastPathComponent) }
        if url.hasPrefix("https://graph.microsoft.com/v1.0/page?") { // our own nextLink: path + skip
            let q = URLComponents(string: url)!.queryItems!
            return list(q.first { $0.name == "path" }!.value!, skip: Int(q.first { $0.name == "skip" }!.value!)!)
        }
        guard url.hasPrefix(Self.base), let sep = url.range(of: ":/", range: url.index(url.startIndex, offsetBy: Self.base.count)..<url.endIndex)
        else { return .init(status: 400) }
        let path = String(url[url.index(url.startIndex, offsetBy: Self.base.count)..<sep.lowerBound]).removingPercentEncoding!
        let action = url[sep.upperBound...]
        switch (r.httpMethod!, action) {
        case ("GET", "content"): return files[path].map { .init(body: $0) } ?? .init(status: 404)
        case ("PUT", "content"): files[path] = r.httpBody!; return FakeHTTP.json(["name": path])
        case ("POST", "createUploadSession"):
            let id = UUID().uuidString
            uploads[id] = Data(); files[".upload-\(id)"] = Data(path.utf8)
            return FakeHTTP.json(["uploadUrl": "https://upload.example.com/session/\(id)"])
        case ("GET", _) where action.hasPrefix("children?"): return list(path, skip: 0)
        default: return .init(status: 400)
        }
    }

    private func list(_ path: String, skip: Int) -> FakeHTTP.Reply {
        var names: [String: Bool] = [:] // child name → is folder
        for key in files.keys where key.hasPrefix(path + "/") {
            let rest = key.dropFirst(path.count + 1).split(separator: "/", omittingEmptySubsequences: false)
            names[String(rest[0]), default: false] = names[String(rest[0])] == true || rest.count > 1
        }
        guard !names.isEmpty else { return .init(status: 404) }
        let sorted = names.keys.sorted()
        let items = sorted.dropFirst(skip).prefix(pageSize).map { n -> [String: Any] in
            names[n]! ? ["name": n, "folder": ["childCount": 1]] : ["name": n, "file": [String: Any]()]
        }
        var body: [String: Any] = ["value": items]
        if skip + pageSize < sorted.count {
            var c = URLComponents(string: "https://graph.microsoft.com/v1.0/page")!
            c.queryItems = [.init(name: "path", value: path), .init(name: "skip", value: "\(skip + pageSize)")]
            body["@odata.nextLink"] = c.url!.absoluteString
        }
        return FakeHTTP.json(body)
    }

    private func chunk(_ r: URLRequest, id: String) -> FakeHTTP.Reply {
        chunkRequests.append(r)
        let range = r.value(forHTTPHeaderField: "Content-Range")!.dropFirst(6).split(whereSeparator: { $0 == "-" || $0 == "/" }).map { Int($0)! }
        guard uploads[id]!.count == range[0], range[1] - range[0] + 1 == r.httpBody!.count else { return .init(status: 416) }
        uploads[id]!.append(r.httpBody!)
        guard range[1] + 1 == range[2] else { return FakeHTTP.json(["nextExpectedRanges": ["\(range[1] + 1)-"]], status: 202) }
        files[String(decoding: files.removeValue(forKey: ".upload-\(id)")!, as: UTF8.self)] = uploads.removeValue(forKey: id)
        return FakeHTTP.json(["name": "done"], status: 201)
    }
}

private func makeTransport(_ drive: FakeOneDrive = FakeOneDrive(), maxFileBytes: Int = SyncLimits().maxEnvelopeBytes) -> (OneDriveTransport, FakeHTTP) {
    let http = FakeHTTP { drive.handle($0) }
    return (OneDriveTransport(client: fakeAuthorized(http, provider: .microsoft(clientID: "test")), pollInterval: 3600,
                              maxFileBytes: maxFileBytes), http)
}

@Suite struct OneDriveTransportTests {
    @Test func manifestAndBundleRoundTrip() throws {
        let drive = FakeOneDrive()
        let (t, _) = makeTransport(drive)
        try t.writeManifest(Data("m".utf8), deviceID: "dev_A")
        try t.writeBundle(Data("b7".utf8), deviceID: "dev_A", sequence: 7)
        #expect(drive.files["keyloom-sync/v1/devices/dev_A/manifest.klsm"] == Data("m".utf8))
        #expect(try t.readManifest(deviceID: "dev_A") == Data("m".utf8))
        #expect(try t.readBundle(deviceID: "dev_A", sequence: 7) == Data("b7".utf8))
        try t.writeManifest(Data("m2".utf8), deviceID: "dev_A") // replaces
        #expect(try t.readManifest(deviceID: "dev_A") == Data("m2".utf8))
    }

    @Test func listingFollowsNextLinkAndSkipsInvalidNames() throws {
        let drive = FakeOneDrive()
        drive.pageSize = 2
        let d = "keyloom-sync/v1/devices"
        for name in ["a", "b", "c-1", "bad name", "-x"] { drive.files["\(d)/\(name)/manifest.klsm"] = Data() }
        drive.files["\(d)/stray.txt"] = Data() // a file, not a device folder
        for name in ["1.klsb", "12.klsb", "5 (1).klsb", "07.klsb", "x.tmp", "0.klsb", "99999999999999999999.klsb"] {
            drive.files["\(d)/a/bundles/\(name)"] = Data()
        }
        drive.files["\(d)/a/bundles/3.klsb/inner"] = Data() // a folder named like a bundle
        let (t, http) = makeTransport(drive)
        #expect(try t.deviceIDs().sorted() == ["a", "b", "c-1"])
        #expect(http.requests.contains { $0.url!.path == "/v1.0/page" })
        #expect(try t.bundleSequences(deviceID: "a").sorted() == [1, 12])
    }

    @Test func missingFolderAndFileAreEmpty() throws {
        let (t, _) = makeTransport()
        #expect(try t.deviceIDs() == [])
        #expect(try t.bundleSequences(deviceID: "dev") == [])
        #expect(try t.readManifest(deviceID: "dev") == nil)
        #expect(try t.readBundle(deviceID: "dev", sequence: 1) == nil)
    }

    @Test func invalidDeviceIDThrowsWithoutRequests() {
        let (t, http) = makeTransport()
        #expect(throws: SyncError.invalidDeviceID("../x")) { try t.readManifest(deviceID: "../x") }
        #expect(throws: SyncError.invalidDeviceID("a/b")) { try t.writeBundle(Data(), deviceID: "a/b", sequence: 1) }
        #expect(throws: SyncError.invalidDeviceID("")) { try t.bundleSequences(deviceID: "") }
        #expect(http.requests.isEmpty)
    }

    @Test func largeWriteUsesUploadSessionWithoutAuthorization() throws {
        let drive = FakeOneDrive()
        let (t, http) = makeTransport(drive)
        var data = Data(repeating: 7, count: 5 << 20)
        for (i, offset) in [0, 3_276_799, 3_276_800, data.count - 1].enumerated() { data[offset] = UInt8(i + 1) } // marks chunk edges
        try t.writeBundle(data, deviceID: "dev", sequence: 2)
        #expect(drive.files["keyloom-sync/v1/devices/dev/bundles/2.klsb"] == data)
        #expect(drive.chunkRequests.count == 2)
        for r in drive.chunkRequests {
            #expect(r.value(forHTTPHeaderField: "Authorization") == nil)
        }
        #expect(drive.chunkRequests.dropLast().allSatisfy { $0.httpBody!.count % 327_680 == 0 })
        #expect(drive.chunkRequests[0].value(forHTTPHeaderField: "Content-Range") == "bytes 0-3276799/5242880")
        let session = http.requests.first { $0.url!.absoluteString.hasSuffix(":/createUploadSession") }
        #expect(session?.value(forHTTPHeaderField: "Authorization") == "Bearer test-token")
        #expect(!http.requests.contains { $0.httpMethod == "PUT" && $0.url!.absoluteString.hasSuffix(":/content") })
    }

    @Test func oversizedWriteIsRefused() {
        let (t, http) = makeTransport(maxFileBytes: 10)
        #expect(throws: SyncError.oversize) { try t.writeManifest(Data(count: 11), deviceID: "dev") }
        #expect(http.requests.isEmpty)
    }

    @Test func nonGraphNextLinkIsRefused() {
        let http = FakeHTTP { r in
            r.url!.host == "graph.microsoft.com"
                ? FakeHTTP.json(["value": [["name": "a", "folder": [:]]], "@odata.nextLink": "https://evil.example.com/next"])
                : FakeHTTP.Reply()
        }
        let t = OneDriveTransport(client: fakeAuthorized(http, provider: .microsoft(clientID: "test")))
        #expect(throws: SyncError.self) { try t.deviceIDs() }
        #expect(http.requests.allSatisfy { $0.url!.host == "graph.microsoft.com" })
    }

    @Test func pollingCallsOnChangeOnlyForDeltaItemsAndResetsOnGone() throws {
        let link = { (token: String) in "https://graph.microsoft.com/v1.0/me/drive/special/approot/delta?token=\(token)" }
        let http = FakeHTTP { r in
            switch URLComponents(url: r.url!, resolvingAgainstBaseURL: false)!.queryItems!.first!.value! {
            case "latest": return FakeHTTP.json(["value": [], "@odata.deltaLink": link("A")])
            case "A": return FakeHTTP.json(["value": [], "@odata.nextLink": link("A2")])
            case "A2": return FakeHTTP.json(["value": [["id": "1", "name": "5.klsb"]], "@odata.deltaLink": link("B")])
            case "B": return FakeHTTP.json(["value": [], "@odata.deltaLink": link("C")])
            case "C": return FakeHTTP.Reply(status: 410)
            default: return FakeHTTP.Reply(status: 500)
            }
        }
        let t = OneDriveTransport(client: fakeAuthorized(http, provider: .microsoft(clientID: "test")), pollInterval: 3600)
        let calls = Counter()
        try t.startWatching { calls.bump() }
        defer { t.stopWatching() }
        #expect(calls.value == 0) // taking the cursor isn't a change
        t.pollOnce() // A → A2: one item
        #expect(calls.value == 1)
        t.pollOnce() // B: nothing
        #expect(calls.value == 1)
        t.pollOnce() // C: 410 → reset, one change
        #expect(calls.value == 2)
        t.pollOnce() // fetches token=latest again, no change
        #expect(calls.value == 2)
        #expect(http.requests.filter { $0.url!.query == "token=latest" }.count == 2)
        t.stopWatching()
        t.pollOnce() // stopped: no request
        #expect(http.requests.count == 6)
    }
}

private final class Counter: @unchecked Sendable {
    private let lock = NSLock()
    private var n = 0
    var value: Int { lock.withLock { n } }
    func bump() { lock.withLock { n += 1 } }
}
