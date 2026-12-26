import Foundation
@testable import KeyloomAppModel
import Testing

/// Opt-in: the real installer (real signer pin, ditto, swap) on two release-signed builds. Skipped unless both are set:
///   KEYLOOM_E2E_CURRENT_APP  release-signed Keyloom.app of version N (copied; the original is never touched)
///   KEYLOOM_E2E_NEW_ZIP      package-dist.sh ZIP of version N+1, signed with the same certificate
/// The version comes from the app inside the ZIP. The old copy goes to a temp folder, not the real Trash.
/// Relaunch and the agent restart are not covered (they need the running app): see docs/development/testing.md.
private let env = ProcessInfo.processInfo.environment
private let enabled = env["KEYLOOM_E2E_CURRENT_APP"] != nil && env["KEYLOOM_E2E_NEW_ZIP"] != nil

@Suite(.enabled(if: enabled, "set KEYLOOM_E2E_CURRENT_APP and KEYLOOM_E2E_NEW_ZIP to run"), .serialized)
struct UpdateInstallerE2ETests {
    let root = FileManager.default.temporaryDirectory.appendingPathComponent("installer-e2e-\(UUID().uuidString)")
    var installed: URL { root.appendingPathComponent("Applications/Keyloom.app") }

    init() throws {
        try FileManager.default.createDirectory(at: installed.deletingLastPathComponent(), withIntermediateDirectories: true)
        try Self.run("/usr/bin/ditto", env["KEYLOOM_E2E_CURRENT_APP"] ?? "", installed.path) // keeps the signature
    }

    @discardableResult
    static func run(_ tool: String, _ args: String...) throws -> Int32 {
        let p = Process()
        p.executableURL = URL(fileURLWithPath: tool)
        p.arguments = args
        p.standardOutput = FileHandle.nullDevice
        p.standardError = FileHandle.nullDevice
        try p.run(); p.waitUntilExit()
        return p.terminationStatus
    }

    static func version(of app: URL) -> String? {
        let info = NSDictionary(contentsOf: app.appendingPathComponent("Contents/Info.plist")) as? [String: Any]
        return info?["KeyloomVersion"] as? String ?? info?["CFBundleShortVersionString"] as? String
    }

    /// The N+1 app unpacked into a scratch folder, so negative cases can alter a copy.
    func unpackedNewApp() throws -> URL {
        let dir = root.appendingPathComponent("new-\(UUID().uuidString)")
        try UpdateInstaller.unzip(URL(fileURLWithPath: env["KEYLOOM_E2E_NEW_ZIP"] ?? ""), to: dir)
        return dir.appendingPathComponent("Keyloom.app")
    }

    func zip(_ app: URL) throws -> URL {
        let zip = root.appendingPathComponent("dl-\(UUID().uuidString)/Keyloom.zip")
        try FileManager.default.createDirectory(at: zip.deletingLastPathComponent(), withIntermediateDirectories: true)
        #expect(try Self.run("/usr/bin/ditto", "-c", "-k", "--keepParent", app.path, zip.path) == 0)
        return zip
    }

    func installer() -> UpdateInstaller {
        UpdateInstaller(currentApp: installed, bundleIdentifier: "com.keyloom.app", discard: { [root] url in
            let to = root.appendingPathComponent("trash-\(UUID().uuidString).app")
            try FileManager.default.moveItem(at: url, to: to)
            return to
        })
    }

    /// The running copy was never moved to the (fake) Trash and still verifies: independent of the versions used.
    func expectUntouched() throws {
        let trashed = try FileManager.default.contentsOfDirectory(atPath: root.path).filter { $0.hasPrefix("trash-") }
        #expect(trashed.isEmpty)
        #expect(try Self.run("/usr/bin/codesign", "--verify", "--strict", "--deep", installed.path) == 0)
    }

    @Test func installsTheSignedUpdateAndKeepsItsSignature() throws {
        defer { try? FileManager.default.removeItem(at: root) }
        let oldVersion = try #require(Self.version(of: installed))
        let newVersion = try #require(Self.version(of: unpackedNewApp()))
        #expect(oldVersion != newVersion, "use two different versions")
        // A copy of the ZIP in a private folder, as UpdateChecker.download leaves it.
        let dl = root.appendingPathComponent("download/Keyloom-\(newVersion).zip")
        try FileManager.default.createDirectory(at: dl.deletingLastPathComponent(), withIntermediateDirectories: true)
        try FileManager.default.copyItem(at: URL(fileURLWithPath: env["KEYLOOM_E2E_NEW_ZIP"] ?? ""), to: dl)

        try installer().install(zip: dl, expectedVersion: newVersion)
        #expect(Self.version(of: installed) == newVersion)
        #expect(try Self.run("/usr/bin/codesign", "--verify", "--strict", "--deep", installed.path) == 0)
    }

    @Test func refusesATamperedUpdate() throws {
        defer { try? FileManager.default.removeItem(at: root) }
        let app = try unpackedNewApp()
        let version = try #require(Self.version(of: app))
        let resource = app.appendingPathComponent("Contents/Resources/update-public-key.txt")
        try (String(contentsOf: resource, encoding: .utf8) + "\n").write(to: resource, atomically: true, encoding: .utf8)
        #expect(throws: UpdateInstaller.Failure.self) { try installer().install(zip: try zip(app), expectedVersion: version) }
        try expectUntouched()
    }

    @Test func refusesAnUpdateSignedBySomeoneElse() throws {
        defer { try? FileManager.default.removeItem(at: root) }
        let app = try unpackedNewApp()
        let version = try #require(Self.version(of: app))
        #expect(try Self.run("/usr/bin/codesign", "--force", "--deep", "--sign", "-", app.path) == 0) // valid, but ad-hoc
        #expect(throws: UpdateInstaller.Failure.self) { try installer().install(zip: try zip(app), expectedVersion: version) }
        try expectUntouched()
    }
}
