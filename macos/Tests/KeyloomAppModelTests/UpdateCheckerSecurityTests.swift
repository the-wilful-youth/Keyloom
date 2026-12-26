import CryptoKit
import Foundation
import Testing
@testable import KeyloomAppModel
import KeyloomUpdate

// Replay/freeze/channel protection and bundled-key loading for UpdateChecker (docs/development/updates.md).

private let zip = Data("zip".utf8)
private let key = Curve25519.Signing.PrivateKey()
private let keyFile = key.publicKey.rawRepresentation.base64EncodedString() + "\n"

private func signed(_ version: String, published: String, expires: String? = nil) -> (Data, Data) {
    let hash = SHA256.hash(data: zip).map { String(format: "%02x", $0) }.joined()
    let m = Data("""
        {"version":"\(version)","build":1,"minimumSystemVersion":"14.0","url":"https://example.com/../x.zip",\
        "sha256":"\(hash)","size":\(zip.count),"releaseNotes":"","publishedAt":"\(published)"\
        \(expires.map { ",\"expiresAt\":\"\($0)\"" } ?? "")}
        """.utf8)
    return (m, Data(try! key.signature(for: m).base64EncodedString().utf8))
}

private func isolatedDefaults() -> UserDefaults { UserDefaults(suiteName: "keyloom-test-\(UUID().uuidString)")! }

@MainActor
private func checker(_ served: (Data, Data), defaults: UserDefaults, keyFile: String? = keyFile,
                     now: Date = ISO8601DateFormatter().date(from: "2027-01-01T00:00:00Z")!) -> UpdateChecker {
    UpdateChecker(publicKeyFile: keyFile, currentVersion: "1.0.0",
                  systemVersion: OperatingSystemVersion(majorVersion: 15, minorVersion: 0, patchVersion: 0),
                  defaults: defaults, now: { now },
                  fetch: singleRelease(manifest: served.0, signature: served.1),
                  download: { _ in
                      let f = FileManager.default.temporaryDirectory.appendingPathComponent("dl-\(UUID().uuidString)")
                      try zip.write(to: f)
                      return f
                  })
}

@MainActor @Test func replayedOlderManifestIsRejectedAfterANewerOneWasSeen() async {
    let d = isolatedDefaults()
    let fresh = checker(signed("1.2.0", published: "2026-12-01T00:00:00Z"), defaults: d)
    await fresh.check()
    #expect(fresh.state == .available(version: "1.2.0", notes: ""))
    // Later, an attacker serves the older (validly signed) 1.1.0 manifest to hide 1.2.0.
    let replay = checker(signed("1.1.0", published: "2026-11-01T00:00:00Z"), defaults: d)
    await replay.check()
    if case .failed(let m) = replay.state { #expect(m.contains("older")) } else { Issue.record("replay accepted: \(replay.state)") }
}

@MainActor @Test func expiredManifestIsRejected() async {
    let u = checker(signed("1.2.0", published: "2026-12-01T00:00:00Z", expires: "2026-12-31T00:00:00Z"), defaults: isolatedDefaults())
    await u.check()
    if case .failed(let m) = u.state { #expect(m.contains("expired")) } else { Issue.record("expired accepted: \(u.state)") }
}

@MainActor @Test func prereleasesNeedOptIn() async {
    let d = isolatedDefaults()
    let beta = signed("1.1.0-beta.1", published: "2026-12-01T00:00:00Z")
    let stable = checker(beta, defaults: d)
    await stable.check()
    #expect(stable.state == .upToDate("1.0.0"))
    d.set(true, forKey: UpdateChecker.includePrereleasesKey)
    let optedIn = checker(beta, defaults: d)
    await optedIn.check()
    #expect(optedIn.state == .available(version: "1.1.0-beta.1", notes: ""))
}

@MainActor @Test func downloadIsVerifiedSafelyNamedAndReadOnly() async throws {
    let u = checker(signed("1.2.0", published: "2026-12-01T00:00:00Z"), defaults: isolatedDefaults())
    await u.check()
    await u.download()
    guard case .downloaded(let file) = u.state else { Issue.record("no download: \(u.state)"); return }
    defer { try? FileManager.default.removeItem(at: file.deletingLastPathComponent()) }
    #expect(file.lastPathComponent == "Keyloom-1.2.0.zip")              // not "x.zip" or ".." from the URL
    let perms = try FileManager.default.attributesOfItem(atPath: file.path)[.posixPermissions] as? Int
    #expect(perms == 0o400)
}

@MainActor @Test func publicKeyIsReadFromTheBundleResources() async throws {
    let app = FileManager.default.temporaryDirectory.appendingPathComponent("Fake-\(UUID().uuidString).app")
    defer { try? FileManager.default.removeItem(at: app) }
    let resources = app.appendingPathComponent("Contents/Resources")
    try FileManager.default.createDirectory(at: resources, withIntermediateDirectories: true)
    try Data("<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>CFBundleIdentifier</key><string>test.fake</string></dict></plist>".utf8)
        .write(to: app.appendingPathComponent("Contents/Info.plist"))
    let keyURL = resources.appendingPathComponent("update-public-key.txt")

    try Data("# comment\nPLACEHOLDER\n".utf8).write(to: keyURL)
    let placeholder = UpdateChecker.bundledPublicKey(in: try #require(Bundle(url: app)))
    #expect(placeholder?.contains("PLACEHOLDER") == true)
    let unverifiable = checker(signed("1.2.0", published: "2026-12-01T00:00:00Z"), defaults: isolatedDefaults(), keyFile: placeholder)
    await unverifiable.check()
    #expect(unverifiable.state == .unverifiable)

    try Data(("# comment\n" + keyFile).utf8).write(to: keyURL)
    let real = UpdateChecker.bundledPublicKey(in: try #require(Bundle(url: app)))
    let ok = checker(signed("1.2.0", published: "2026-12-01T00:00:00Z"), defaults: isolatedDefaults(), keyFile: real)
    await ok.check()
    #expect(ok.state == .available(version: "1.2.0", notes: ""))
}
