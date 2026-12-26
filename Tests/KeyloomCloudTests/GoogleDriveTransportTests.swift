import Foundation
import Testing
@testable import KeyloomCloud
import KeyloomSync

/// In-memory appDataFolder answering the list, media, resumable-upload and changes calls GoogleDriveTransport makes.
private final class FakeDrive: @unchecked Sendable {
    struct File { var id: String; var name: String; var data: Data; var modified: Int }
    private let lock = NSLock()
    var files: [File] = []
    var pageSize = 2 // small, so listings page
    var changeBatches: [[String]] = []
    var locationHost = "www.googleapis.com"
    private var sessions: [String: (fileID: String?, name: String?)] = [:]
    private var clock = 0

    func add(_ name: String, _ data: Data = Data("x".utf8)) {
        clock += 1
        files.append(File(id: "f\(files.count + 1)", name: name, data: data, modified: clock))
    }

    func handle(_ req: URLRequest) -> FakeHTTP.Reply {
        lock.withLock {
            let u = URLComponents(url: req.url!, resolvingAgainstBaseURL: false)!
            let q = Dictionary((u.queryItems ?? []).map { ($0.name, $0.value ?? "") }, uniquingKeysWith: { $1 })
            switch (req.httpMethod!, u.path) {
            case ("GET", "/drive/v3/files"):
                let start = Int(q["pageToken"] ?? "0")!, end = min(start + pageSize, files.count)
                var body: [String: Any] = ["files": files[start..<end].map {
                    ["id": $0.id, "name": $0.name, "modifiedTime": String(format: "2026-12-25T00:%02d:00.000Z", $0.modified)]
                }]
                if end < files.count { body["nextPageToken"] = String(end) }
                return FakeHTTP.json(body)
            case ("GET", let p) where p.hasPrefix("/drive/v3/files/"):
                guard let f = files.first(where: { $0.id == u.path.split(separator: "/").last.map(String.init) }) else { return .init(status: 404) }
                return .init(body: f.data)
            case ("POST", "/upload/drive/v3/files"):
                let meta = try! JSONSerialization.jsonObject(with: req.httpBody!) as! [String: Any]
                #expect(meta["parents"] as? [String] == ["appDataFolder"])
                return session(fileID: nil, name: meta["name"] as? String)
            case ("PATCH", let p) where p.hasPrefix("/upload/drive/v3/files/"):
                let id = String(p.split(separator: "/").last!)
                return files.contains { $0.id == id } ? session(fileID: id, name: nil) : .init(status: 404)
            case ("PUT", "/upload/drive/v3/files"):
                guard let s = sessions.removeValue(forKey: q["upload_id"] ?? "") else { return .init(status: 404) }
                clock += 1
                if let id = s.fileID, let i = files.firstIndex(where: { $0.id == id }) {
                    files[i].data = req.httpBody ?? Data(); files[i].modified = clock
                    return FakeHTTP.json(["id": id])
                }
                let id = "f\(files.count + 1)"
                files.append(File(id: id, name: s.name!, data: req.httpBody ?? Data(), modified: clock))
                return FakeHTTP.json(["id": id])
            case ("GET", "/drive/v3/changes/startPageToken"):
                return FakeHTTP.json(["startPageToken": "t0"])
            case ("GET", "/drive/v3/changes"):
                let batch = changeBatches.isEmpty ? [] : changeBatches.removeFirst()
                return FakeHTTP.json(["changes": batch.map { ["fileId": $0] }, "newStartPageToken": "t\(clock)"])
            default:
                return .init(status: 500)
            }
        }
    }

    private func session(fileID: String?, name: String?) -> FakeHTTP.Reply {
        let token = "u\(sessions.count + clock)"
        sessions[token] = (fileID, name)
        return .init(headers: ["Location": "https://\(locationHost)/upload/drive/v3/files?uploadType=resumable&upload_id=\(token)"])
    }
}

private func makeDrive(maxFileBytes: Int = SyncLimits().maxEnvelopeBytes) -> (GoogleDriveTransport, FakeDrive, FakeHTTP) {
    let drive = FakeDrive()
    let http = FakeHTTP { drive.handle($0) }
    return (GoogleDriveTransport(client: fakeAuthorized(http), pollInterval: 3600, maxFileBytes: maxFileBytes), drive, http)
}

@Test func driveWriteThenReadRoundTripsManifestAndBundle() throws {
    let (t, drive, http) = makeDrive()
    try t.writeManifest(Data("manifest".utf8), deviceID: "mac-A")
    try t.writeBundle(Data("bundle".utf8), deviceID: "mac-A", sequence: 7)
    #expect(drive.files.map(\.name).sorted() == ["devices.mac-A.bundles.7.klsb", "devices.mac-A.manifest.klsm"])
    #expect(try t.readManifest(deviceID: "mac-A") == Data("manifest".utf8))
    #expect(try t.readBundle(deviceID: "mac-A", sequence: 7) == Data("bundle".utf8))
    #expect(try t.readBundle(deviceID: "mac-A", sequence: 8) == nil)
    #expect(try t.readManifest(deviceID: "mac-B") == nil)
    #expect(try t.deviceIDs() == ["mac-A"])
    #expect(http.requests.allSatisfy { $0.value(forHTTPHeaderField: "Authorization") == "Bearer test-token" })
}

@Test func driveListingPagesAndSkipsInvalidNames() throws {
    let (t, drive, http) = makeDrive()
    for name in ["devices.A.manifest.klsm", "devices.A.bundles.1.klsb", "devices.A.bundles.2.klsb", "devices.A.bundles.10.klsb",
                 "devices.A.bundles.3 (1).klsb", "devices.A.bundles.03.klsb", "devices.A.bundles.0.klsb",
                 "devices.A.bundles.99999999999999999999.klsb", "devices.bad!id.manifest.klsm", "devices.B.manifest.klsm", "notes.txt"] {
        drive.add(name)
    }
    #expect(try t.deviceIDs().sorted() == ["A", "B"])
    #expect(try t.bundleSequences(deviceID: "A").sorted() == [1, 2, 10])
    #expect(try t.bundleSequences(deviceID: "B") == [])
    let lists = http.requests.filter { $0.url!.path == "/drive/v3/files" }
    #expect(lists.count == 6) // 11 files, 2 per page; bundleSequences reused the listing
    #expect(lists.last!.url!.query!.contains("pageToken=10"))
}

@Test func driveUpdatePatchesTheSameFile() throws {
    let (t, drive, http) = makeDrive()
    try t.writeManifest(Data("v1".utf8), deviceID: "A")
    try t.writeManifest(Data("v2".utf8), deviceID: "A")
    #expect(drive.files.count == 1)
    #expect(drive.files[0].data == Data("v2".utf8))
    #expect(http.requests.contains { $0.httpMethod == "PATCH" && $0.url!.path == "/upload/drive/v3/files/\(drive.files[0].id)" })
    // A fresh transport (app relaunch) finds the existing file instead of creating a duplicate.
    let again = GoogleDriveTransport(client: fakeAuthorized(http))
    try again.writeManifest(Data("v3".utf8), deviceID: "A")
    #expect(drive.files.count == 1)
}

@Test func driveDuplicateNamesResolveToTheNewestFile() throws {
    let (t, drive, _) = makeDrive()
    drive.add("devices.A.manifest.klsm", Data("old".utf8))
    drive.add("devices.A.manifest.klsm", Data("new".utf8))
    #expect(try t.readManifest(deviceID: "A") == Data("new".utf8))
}

@Test func driveRejectsInvalidDeviceIDsAndOversizedFiles() throws {
    let (t, drive, http) = makeDrive(maxFileBytes: 4)
    #expect(throws: SyncError.invalidDeviceID("../x")) { try t.readManifest(deviceID: "../x") }
    #expect(throws: SyncError.invalidDeviceID("a.b")) { try t.writeBundle(Data(), deviceID: "a.b", sequence: 1) }
    #expect(throws: SyncError.oversize) { try t.writeManifest(Data(count: 5), deviceID: "A") }
    #expect(http.requests.isEmpty)
    drive.add("devices.A.bundles.1.klsb", Data(count: 5))
    #expect(throws: SyncError.oversize) { try t.readBundle(deviceID: "A", sequence: 1) }
}

@Test func driveRefusesAnUploadLocationOutsideGoogle() throws {
    let (t, drive, http) = makeDrive()
    drive.locationHost = "evil.example"
    #expect(throws: SyncError.self) { try t.writeManifest(Data("m".utf8), deviceID: "A") }
    #expect(!http.requests.contains { $0.url!.host == "evil.example" })
}

@Test func drivePollCallsOnChangeOnlyWhenTheFeedHasChanges() throws {
    let (t, drive, _) = makeDrive()
    let fired = Counter()
    try t.startWatching { fired.n += 1 } // its first tick fetches the start token
    t.pollOnce()
    #expect(fired.n == 0)
    drive.changeBatches = [["f1"]]
    t.pollOnce()
    #expect(fired.n == 1)
    t.pollOnce()
    #expect(fired.n == 1)
    t.stopWatching()
    drive.changeBatches = [["f2"]]
    t.pollOnce()
    #expect(fired.n == 1)
}

private final class Counter: @unchecked Sendable { var n = 0 }
