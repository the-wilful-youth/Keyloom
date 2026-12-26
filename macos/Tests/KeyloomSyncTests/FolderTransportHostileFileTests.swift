import Foundation
import Testing
@testable import KeyloomSync

// Threat model D-SY-9: files in the sync folder are hostile. No symlinks, regular files only, size caps.

private func manifestURL(_ folder: URL, _ id: String) -> URL { deviceDir(folder, id).appendingPathComponent("manifest.klsm") }

private func makeDeviceDir(_ folder: URL, _ id: String) throws {
    try FileManager.default.createDirectory(at: deviceDir(folder, id).appendingPathComponent("bundles"), withIntermediateDirectories: true)
}

/// A target outside the sync folder that a planted link points at.
private func outsideFile(_ contents: String = "secret") throws -> URL {
    let url = makeTempFolder().appendingPathComponent("target")
    try Data(contents.utf8).write(to: url)
    return url
}

private func isTransportError(_ body: () throws -> Any?) -> Bool {
    do { _ = try body(); return false } catch let SyncError.transport(why) { return !why.isEmpty } catch { return false }
}

@Test func normalFilesStillRoundTrip() throws {
    let folder = makeTempFolder()
    let t = FolderTransport(url: folder)
    #expect(try t.readManifest(deviceID: "A") == nil)
    try t.writeManifest(Data("m".utf8), deviceID: "A")
    try t.writeBundle(Data("b".utf8), deviceID: "A", sequence: 7)
    #expect(try t.readManifest(deviceID: "A") == Data("m".utf8))
    #expect(try t.readBundle(deviceID: "A", sequence: 7) == Data("b".utf8))
    #expect(try t.readBundle(deviceID: "A", sequence: 8) == nil)
    #expect(try t.deviceIDs() == ["A"])
    #expect(try t.bundleSequences(deviceID: "A") == [7])
}

@Test func symlinkedManifestAndBundleAreRefusedNotFollowed() throws {
    let folder = makeTempFolder()
    try makeDeviceDir(folder, "B")
    let target = try outsideFile()
    let fm = FileManager.default
    try fm.createSymbolicLink(at: manifestURL(folder, "B"), withDestinationURL: target)
    try fm.createSymbolicLink(at: deviceDir(folder, "B").appendingPathComponent("bundles/1.klsb"), withDestinationURL: target)
    let t = FolderTransport(url: folder)
    #expect(isTransportError { try t.readManifest(deviceID: "B") })
    #expect(isTransportError { try t.readBundle(deviceID: "B", sequence: 1) })

    // A link to an unbounded device must be refused before any read.
    try fm.removeItem(at: manifestURL(folder, "B"))
    try fm.createSymbolicLink(atPath: manifestURL(folder, "B").path, withDestinationPath: "/dev/zero")
    #expect(isTransportError { try t.readManifest(deviceID: "B") })
}

@Test(.timeLimit(.minutes(1))) func fifoIsRefusedWithoutBlocking() throws {
    let folder = makeTempFolder()
    try makeDeviceDir(folder, "B")
    #expect(mkfifo(manifestURL(folder, "B").path, 0o600) == 0)
    let start = Date()
    #expect(isTransportError { try FolderTransport(url: folder).readManifest(deviceID: "B") })
    #expect(Date().timeIntervalSince(start) < 5)
}

@Test func oversizedRegularFileIsRefused() throws {
    let folder = makeTempFolder()
    try makeDeviceDir(folder, "B")
    try Data(count: 65).write(to: manifestURL(folder, "B"))
    let t = FolderTransport(url: folder, maxFileBytes: 64)
    #expect(throws: SyncError.oversize) { try t.readManifest(deviceID: "B") }
    try Data(count: 64).write(to: manifestURL(folder, "B"))
    #expect(try t.readManifest(deviceID: "B")?.count == 64)
}

@Test func symlinkedDeviceFolderIsNotADeviceAndIsNeverWrittenThrough() throws {
    let folder = makeTempFolder()
    let outside = makeTempFolder()
    try Data("outside".utf8).write(to: outside.appendingPathComponent("manifest.klsm"))
    let devices = folder.appendingPathComponent("keyloom-sync/v1/devices")
    try FileManager.default.createDirectory(at: devices, withIntermediateDirectories: true)
    try FileManager.default.createSymbolicLink(at: devices.appendingPathComponent("B"), withDestinationURL: outside)
    let t = FolderTransport(url: folder)

    #expect(try t.deviceIDs().isEmpty)
    #expect(try t.bundleSequences(deviceID: "B").isEmpty)
    #expect(isTransportError { try t.readManifest(deviceID: "B") })
    #expect(isTransportError { try t.writeManifest(Data("evil".utf8), deviceID: "B") })
    #expect(isTransportError { try t.writeBundle(Data("evil".utf8), deviceID: "B", sequence: 1) })
    let left = try FileManager.default.contentsOfDirectory(atPath: outside.path)
    #expect(left == ["manifest.klsm"])
    #expect(try Data(contentsOf: outside.appendingPathComponent("manifest.klsm")) == Data("outside".utf8))
}

@Test func symlinkedSyncTreeIsRefusedForWritesAndWatching() throws {
    let folder = makeTempFolder()
    let outside = makeTempFolder()
    try FileManager.default.createSymbolicLink(at: folder.appendingPathComponent("keyloom-sync"), withDestinationURL: outside)
    let t = FolderTransport(url: folder)
    #expect(isTransportError { try t.writeManifest(Data("evil".utf8), deviceID: "A") })
    #expect(isTransportError { try t.startWatching {} })
    t.stopWatching()
    #expect(try FileManager.default.contentsOfDirectory(atPath: outside.path).isEmpty)
}

@Test func hostilePeerFileBecomesAnIssueAndSyncCarriesOn() throws {
    let folder = makeTempFolder()
    let code = SyncKeyring.generate().recoveryCode
    let a = Device("A", folder: folder, keyring: try SyncKeyring(recoveryCode: code))
    let c = Device("C", folder: folder, keyring: try SyncKeyring(recoveryCode: code))
    try makeDeviceDir(folder, "B")
    #expect(mkfifo(manifestURL(folder, "B").path, 0o600) == 0)
    c.db.edit("x", "from C")
    _ = try c.engine.syncOnce()
    let result = try a.engine.syncOnce()
    #expect(result.issues.contains { $0.deviceID == "B" })
    #expect(a.db.text("x") == "from C")
}
