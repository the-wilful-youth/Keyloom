import Foundation
@testable import KeyloomAppModel
import Testing

/// UpdateInstaller with real ditto and real file moves in a temp folder; signature check and Trash are fakes.
struct UpdateInstallerTests {
    let root = FileManager.default.temporaryDirectory.appendingPathComponent("installer-\(UUID().uuidString)")
    var applications: URL { root.appendingPathComponent("Applications") }
    var installed: URL { applications.appendingPathComponent("Keyloom.app") }
    var trash: URL { root.appendingPathComponent("Trash") }

    init() throws {
        try FileManager.default.createDirectory(at: applications, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: trash, withIntermediateDirectories: true)
        try makeApp(at: installed, id: "com.keyloom.app", version: "1.1.0")
    }

    func makeApp(at url: URL, id: String, version: String) throws {
        let contents = url.appendingPathComponent("Contents")
        try FileManager.default.createDirectory(at: contents, withIntermediateDirectories: true)
        try (["CFBundleIdentifier": id, "KeyloomVersion": version] as NSDictionary).write(to: contents.appendingPathComponent("Info.plist"))
    }

    /// A ZIP holding one Keyloom.app, made the way package-dist.sh does (ditto --keepParent).
    func makeZip(id: String = "com.keyloom.app", version: String = "1.1.1") throws -> URL {
        let src = root.appendingPathComponent("src-\(UUID().uuidString)/Keyloom.app")
        try makeApp(at: src, id: id, version: version)
        let zip = root.appendingPathComponent("download-\(UUID().uuidString)/Keyloom-\(version).zip")
        try FileManager.default.createDirectory(at: zip.deletingLastPathComponent(), withIntermediateDirectories: true)
        let p = Process()
        p.executableURL = URL(fileURLWithPath: "/usr/bin/ditto")
        p.arguments = ["-c", "-k", "--keepParent", src.path, zip.path]
        try p.run(); p.waitUntilExit()
        #expect(p.terminationStatus == 0)
        return zip
    }

    func installer(signatureOK: Bool = true) -> UpdateInstaller {
        UpdateInstaller(currentApp: installed, bundleIdentifier: "com.keyloom.app",
                        checkSignature: { _, _ in if !signatureOK { throw UpdateInstaller.Failure("bad signature") } },
                        discard: { [trash] url in
                            let to = trash.appendingPathComponent(UUID().uuidString + ".app")
                            try FileManager.default.moveItem(at: url, to: to)
                            return to
                        })
    }

    func installedVersion() -> String? {
        (NSDictionary(contentsOf: installed.appendingPathComponent("Contents/Info.plist")) as? [String: Any])?["KeyloomVersion"] as? String
    }

    func leftovers() throws -> [String] {
        try FileManager.default.contentsOfDirectory(atPath: applications.path).filter { $0 != "Keyloom.app" }
    }

    @Test func installsTheNewVersionAndTrashesTheOldOne() throws {
        defer { try? FileManager.default.removeItem(at: root) }
        let result = try installer().install(zip: try makeZip(), expectedVersion: "1.1.1")
        #expect(result.standardizedFileURL == installed.standardizedFileURL)
        #expect(installedVersion() == "1.1.1")
        #expect(try leftovers().isEmpty)
        let trashed = try FileManager.default.contentsOfDirectory(at: trash, includingPropertiesForKeys: nil)
        #expect(trashed.count == 1)
        #expect((NSDictionary(contentsOf: trashed[0].appendingPathComponent("Contents/Info.plist")) as? [String: Any])?["KeyloomVersion"] as? String == "1.1.0")
    }

    @Test(arguments: [
        ("com.example.other", "1.1.1", false), // not Keyloom
        ("com.keyloom.app", "1.2.0", false),   // not the version the signed manifest named
        ("com.keyloom.app", "1.1.1", true),    // right app, but signed by someone else
    ])
    func refusesAndLeavesTheRunningAppUntouched(id: String, version: String, badSignature: Bool) throws {
        defer { try? FileManager.default.removeItem(at: root) }
        #expect(throws: UpdateInstaller.Failure.self) {
            try installer(signatureOK: !badSignature).install(zip: try makeZip(id: id, version: version), expectedVersion: "1.1.1")
        }
        #expect(installedVersion() == "1.1.0")
        #expect(try leftovers().isEmpty)
        #expect(try FileManager.default.contentsOfDirectory(atPath: trash.path).isEmpty)
    }

    @Test func refusesLocationsThatCantBeReplacedInPlace() {
        func reason(_ path: String) -> String? {
            UpdateInstaller(currentApp: URL(fileURLWithPath: path), checkSignature: { _, _ in }, discard: { $0 }).whyNotInstallable
        }
        #expect(reason("/private/var/folders/x/AppTranslocation/ABC/d/Keyloom.app") != nil)
        #expect(reason("/Volumes/Keyloom 1.1.1/Keyloom.app") != nil)
        #expect(reason("/usr/local/bin/keyloom") != nil)
        #expect(reason("/System/Applications/Keyloom.app") != nil) // not writable
        defer { try? FileManager.default.removeItem(at: root) }
        #expect(installer().whyNotInstallable == nil)
    }

    /// The real check: an unsigned (or ad-hoc) installed copy has no certificate to pin, so nothing is installed.
    @Test func realSignatureCheckRefusesUnsignedApps() throws {
        defer { try? FileManager.default.removeItem(at: root) }
        let other = root.appendingPathComponent("other/Keyloom.app")
        try makeApp(at: other, id: "com.keyloom.app", version: "1.1.1")
        #expect(throws: UpdateInstaller.Failure.self) { try UpdateInstaller.sameSignerCheck(other, installed) }
    }
}
