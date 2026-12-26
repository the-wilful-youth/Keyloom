import CryptoKit
import Foundation
import Testing
@testable import KeyloomAppModel

// A beta build identifies itself through Info.plist `KeyloomVersion` (CFBundleShortVersionString must stay numeric).

private func fakeBundle(_ keys: [String: String]) throws -> Bundle {
    let app = FileManager.default.temporaryDirectory.appendingPathComponent("Ver-\(UUID().uuidString).app")
    try FileManager.default.createDirectory(at: app.appendingPathComponent("Contents"), withIntermediateDirectories: true)
    let plist = try PropertyListSerialization.data(fromPropertyList: keys.merging(["CFBundleIdentifier": "test.ver"]) { a, _ in a },
                                                   format: .xml, options: 0)
    try plist.write(to: app.appendingPathComponent("Contents/Info.plist"))
    return try #require(Bundle(url: app))
}

@MainActor @Test func betaBuildIsOfferedTheFinalReleaseThroughKeyloomVersion() async throws {
    let beta = try fakeBundle(["CFBundleShortVersionString": "1.0.0", "KeyloomVersion": "1.0.0-beta.1"])
    let plain = try fakeBundle(["CFBundleShortVersionString": "1.0.0"])
    defer { for b in [beta, plain] { try? FileManager.default.removeItem(at: b.bundleURL) } }
    #expect(UpdateChecker.bundleVersion(in: beta) == "1.0.0-beta.1")
    #expect(UpdateChecker.bundleVersion(in: plain) == "1.0.0")

    let key = Curve25519.Signing.PrivateKey()
    let manifest = Data("""
        {"version":"1.0.0","build":1,"minimumSystemVersion":"14.0","url":"https://example.com/k.zip",\
        "sha256":"\(String(repeating: "0", count: 64))","size":1,"releaseNotes":"","publishedAt":"2026-12-01T00:00:00Z"}
        """.utf8)
    let sig = Data(try key.signature(for: manifest).base64EncodedString().utf8)
    func check(_ bundle: Bundle) async -> UpdateChecker.State {
        let u = UpdateChecker(publicKeyFile: key.publicKey.rawRepresentation.base64EncodedString(),
                              currentVersion: UpdateChecker.bundleVersion(in: bundle),
                              systemVersion: OperatingSystemVersion(majorVersion: 15, minorVersion: 0, patchVersion: 0),
                              defaults: UserDefaults(suiteName: "keyloom-test-\(UUID().uuidString)")!,
                              now: { ISO8601DateFormatter().date(from: "2026-12-02T00:00:00Z")! },
                              fetch: singleRelease(manifest: manifest, signature: sig))
        await u.check()
        return u.state
    }
    #expect(await check(beta) == .available(version: "1.0.0", notes: ""))
    #expect(await check(plain) == .upToDate("1.0.0"))
}

@MainActor @Test func prereleaseBuildIsOfferedTheNextBetaUnlessTheUserOptedOut() async throws {
    let key = Curve25519.Signing.PrivateKey()
    let manifest = Data("""
        {"version":"1.0.0-beta.2","build":2,"minimumSystemVersion":"14.0","url":"https://example.com/k.zip",\
        "sha256":"\(String(repeating: "0", count: 64))","size":1,"releaseNotes":"","publishedAt":"2026-12-01T00:00:00Z"}
        """.utf8)
    let sig = Data(try key.signature(for: manifest).base64EncodedString().utf8)
    func check(running: String, optIn: Bool?) async -> UpdateChecker.State {
        let d = UserDefaults(suiteName: "keyloom-test-\(UUID().uuidString)")!
        if let optIn { d.set(optIn, forKey: UpdateChecker.includePrereleasesKey) }
        let u = UpdateChecker(publicKeyFile: key.publicKey.rawRepresentation.base64EncodedString(), currentVersion: running,
                              systemVersion: OperatingSystemVersion(majorVersion: 15, minorVersion: 0, patchVersion: 0),
                              defaults: d, now: { ISO8601DateFormatter().date(from: "2026-12-02T00:00:00Z")! },
                              fetch: singleRelease(manifest: manifest, signature: sig))
        await u.check()
        return u.state
    }
    #expect(await check(running: "1.0.0-beta.1", optIn: nil) == .available(version: "1.0.0-beta.2", notes: ""))
    #expect(await check(running: "1.0.0-beta.1", optIn: false) == .upToDate("1.0.0-beta.1")) // explicit setting wins
    #expect(await check(running: "0.9.0", optIn: nil) == .upToDate("0.9.0"))                // stable build: unchanged
}
