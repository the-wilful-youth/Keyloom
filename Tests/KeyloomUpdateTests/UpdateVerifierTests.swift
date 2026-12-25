import CryptoKit
import Foundation
import Testing
@testable import KeyloomUpdate

private let artifact = Data("Keyloom.zip bytes".utf8)

private func manifestData(version: String = "1.2.0", sha: String? = nil, size: Int? = nil,
                          url: String = "https://example.invalid/Keyloom-1.2.0.zip") throws -> Data {
    let m = UpdateManifest(version: version, build: 12, minimumSystemVersion: "14.0", url: URL(string: url)!,
                           sha256: sha ?? SHA256.hash(data: artifact).map { String(format: "%02x", $0) }.joined(),
                           size: size ?? artifact.count, releaseNotes: "Fixes.",
                           publishedAt: Date(timeIntervalSince1970: 1_800_000_000))
    return try UpdateManifest.encoder.encode(m)
}

private func sign(_ data: Data, _ key: Curve25519.Signing.PrivateKey) throws -> String {
    try key.signature(for: data).base64EncodedString()
}

@Test func roundTrip() throws {
    let key = Curve25519.Signing.PrivateKey()
    let data = try manifestData()
    let v = UpdateVerifier(publicKey: key.publicKey)
    let m = try v.verifyManifest(data, signature: try sign(data, key))
    #expect(m.version == "1.2.0")
    #expect(try UpdatePolicy(currentVersion: "1.1.9", now: Date()).evaluate(m).0 == .offer)
    #expect(try UpdatePolicy(currentVersion: "1.2.0", now: Date()).evaluate(m).0 == .notNewer)
    let file = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    try artifact.write(to: file); defer { try? FileManager.default.removeItem(at: file) }
    try v.verifyArtifact(at: file, against: m)
}

@Test func tamperedManifestRejected() throws {
    let key = Curve25519.Signing.PrivateKey()
    let data = try manifestData()
    let sig = try sign(data, key)
    var tampered = data
    tampered[tampered.firstIndex(of: UInt8(ascii: "2"))!] = UInt8(ascii: "9")
    #expect(throws: UpdateError.badSignature) { try UpdateVerifier(publicKey: key.publicKey).verifyManifest(tampered, signature: sig) }
}

@Test func wrongKeyRejected() throws {
    let data = try manifestData()
    let sig = try sign(data, Curve25519.Signing.PrivateKey())
    #expect(throws: UpdateError.badSignature) {
        try UpdateVerifier(publicKey: Curve25519.Signing.PrivateKey().publicKey).verifyManifest(data, signature: sig)
    }
    #expect(throws: UpdateError.invalidSignatureEncoding) {
        try UpdateVerifier(publicKey: Curve25519.Signing.PrivateKey().publicKey).verifyManifest(data, signature: "nope")
    }
}

@Test func signedButInsecureURLRejected() throws {
    let key = Curve25519.Signing.PrivateKey()
    let data = try manifestData(url: "http://example.invalid/k.zip")
    #expect(throws: UpdateError.insecureURL) { try UpdateVerifier(publicKey: key.publicKey).verifyManifest(data, signature: try sign(data, key)) }
}

@Test func hashAndSizeMismatch() throws {
    let key = Curve25519.Signing.PrivateKey()
    let v = UpdateVerifier(publicKey: key.publicKey)
    let file = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    try artifact.write(to: file); defer { try? FileManager.default.removeItem(at: file) }

    let badHash = try manifestData(sha: String(repeating: "0", count: 64))
    let m1 = try v.verifyManifest(badHash, signature: try sign(badHash, key))
    #expect(throws: UpdateError.self) { try v.verifyArtifact(at: file, against: m1) }
    do { try v.verifyArtifact(at: file, against: m1); Issue.record("expected hash mismatch") }
    catch UpdateError.hashMismatch {} catch { Issue.record("unexpected \(error)") }

    let badSize = try manifestData(size: artifact.count + 1)
    let m2 = try v.verifyManifest(badSize, signature: try sign(badSize, key))
    #expect(throws: UpdateError.sizeMismatch(expected: artifact.count + 1, actual: artifact.count)) {
        try v.verifyArtifact(at: file, against: m2)
    }
}

@Test func versionComparison() throws {
    let ordered = ["0.9.9", "1.0.0-alpha", "1.0.0-alpha.1", "1.0.0-alpha.beta", "1.0.0-beta.2", "1.0.0-beta.11",
                   "1.0.0-rc.1", "1.0.0", "1.0.1", "1.2", "1.10.0", "v2.0.0"]
    let parsed = try ordered.map(SemanticVersion.init)
    for (a, b) in zip(parsed, parsed.dropFirst()) { #expect(a < b, "\(a) < \(b)") }
    #expect(try SemanticVersion("1.2") == SemanticVersion("1.2.0+build.7"))
    for bad in ["", "1.x", "1.2.3.4", "-1.0.0", "1.0.0-"] {
        #expect(throws: UpdateError.invalidVersion(bad)) { try SemanticVersion(bad) }
    }
}

@Test func publicKeyFile() throws {
    let shipped = try String(contentsOf: URL(fileURLWithPath: #filePath)
        .deletingLastPathComponent().appendingPathComponent("../../Packaging/update-public-key.txt").standardized,
        encoding: .utf8)
    // The shipped file carries the production key from the 2026-12-07 key ceremony (docs/development/release-process.md).
    #expect(try UpdateVerifier(publicKeyFile: shipped).publicKey.rawRepresentation.base64EncodedString()
            == "ISyX3cFZ7SkGMeh4fJbLNwNRNOMb5LMGOlRcuWH3KaI=")
    #expect(throws: UpdateError.noPublicKey) { try UpdateVerifier(publicKeyFile: "# comment\nPLACEHOLDER\n") }
    #expect(throws: UpdateError.invalidPublicKey) { try UpdateVerifier(publicKeyFile: "# c\nAAAA\n") }
    let key = Curve25519.Signing.PrivateKey()
    let v = try UpdateVerifier(publicKeyFile: "# comment\n\(key.publicKey.rawRepresentation.base64EncodedString())\n")
    #expect(v.publicKey.rawRepresentation == key.publicKey.rawRepresentation)
}

// MARK: UpdatePolicy (replay, freeze, downgrade, channels)

private func manifest(_ version: String, published: TimeInterval, expires: TimeInterval? = nil) -> UpdateManifest {
    UpdateManifest(version: version, build: 1, minimumSystemVersion: "14.0", url: URL(string: "https://example.invalid/k.zip")!,
                   sha256: String(repeating: "a", count: 64), size: 1, releaseNotes: "",
                   publishedAt: Date(timeIntervalSince1970: published), expiresAt: expires.map(Date.init(timeIntervalSince1970:)))
}

@Test func policyOffersOnlyNewerVersions() throws {
    let p = UpdatePolicy(currentVersion: "1.2.0", now: Date(timeIntervalSince1970: 2_000))
    #expect(try p.evaluate(manifest("1.3.0", published: 1_000)).0 == .offer)
    #expect(try p.evaluate(manifest("1.2.0", published: 1_000)).0 == .notNewer)
    #expect(try p.evaluate(manifest("1.1.9", published: 1_000)).0 == .notNewer) // downgrade never offered
}

@Test func policyRejectsReplayedOlderManifest() throws {
    let last = UpdateRecord(version: "1.3.0", publishedAt: Date(timeIntervalSince1970: 1_000))
    let p = UpdatePolicy(currentVersion: "1.0.0", lastAccepted: [.stable: last], now: Date(timeIntervalSince1970: 5_000))
    #expect(throws: UpdateError.staleManifest) { try p.evaluate(manifest("1.2.0", published: 999)) }
    let same = try p.evaluate(manifest("1.3.0", published: 1_000))
    #expect(same.0 == .offer && same.record == nil)                     // same manifest again: fine, nothing to store
    let newer = try p.evaluate(manifest("1.4.0", published: 1_001))
    #expect(newer.record == UpdateRecord(version: "1.4.0", publishedAt: Date(timeIntervalSince1970: 1_001)))
    #expect(try UpdatePolicy(currentVersion: "1.0.0").evaluate(manifest("1.2.0", published: 1)).record != nil) // first check records
}

@Test func policyRejectsExpiredManifest() throws {
    let p = UpdatePolicy(currentVersion: "1.0.0", now: Date(timeIntervalSince1970: 2_000))
    #expect(throws: UpdateError.expired(Date(timeIntervalSince1970: 2_000))) { try p.evaluate(manifest("1.1.0", published: 1_000, expires: 2_000)) }
    #expect(try p.evaluate(manifest("1.1.0", published: 1_000, expires: 2_001)).0 == .offer)
}

@Test func policySeparatesPrereleaseChannel() throws {
    let stable = UpdatePolicy(currentVersion: "1.0.0")
    let beta = manifest("1.1.0-beta.1", published: 2_000)
    let ignored = try stable.evaluate(beta)
    #expect(ignored.0 == .ignoredPrerelease && ignored.record == nil)   // never recorded: can't poison the stable floor
    var optedIn = stable; optedIn.includePrereleases = true
    #expect(try optedIn.evaluate(beta).0 == .offer)
    // A beta accepted later than the stable release doesn't make the stable manifest stale.
    optedIn.lastAccepted = [.prerelease: UpdateRecord(version: "1.1.0-beta.1", publishedAt: Date(timeIntervalSince1970: 2_000))]
    #expect(try optedIn.evaluate(manifest("1.0.1", published: 1_500)).0 == .offer)
    #expect(throws: UpdateError.staleManifest) { try optedIn.evaluate(manifest("1.1.0-beta.0", published: 1_999)) }
}

@Test func expiresAtRoundTripsAndIsOptional() throws {
    let key = Curve25519.Signing.PrivateKey()
    let data = try UpdateManifest.encoder.encode(manifest("1.1.0", published: 1_000, expires: 9_000))
    let m = try UpdateVerifier(publicKey: key.publicKey).verifyManifest(data, signature: try sign(data, key))
    #expect(m.expiresAt == Date(timeIntervalSince1970: 9_000))
    let old = try manifestData() // no expiresAt key at all
    #expect(try UpdateVerifier(publicKey: key.publicKey).verifyManifest(old, signature: try sign(old, key)).expiresAt == nil)
}

@Test func prereleaseIdentifiersAreStrict() {
    for bad in ["1.0.0-a/b", "1.0.0-..", "1.0.0-a..b", "1.0.0-é", "1.0.0-a b"] {
        #expect(throws: UpdateError.invalidVersion(bad)) { try SemanticVersion(bad) }
    }
    #expect((try? SemanticVersion("1.0.0-rc-1.2"))?.isPrerelease == true)
}

@Test func nonASCIIHexRejected() throws {
    let key = Curve25519.Signing.PrivateKey()
    let data = try manifestData(sha: String(repeating: "\u{FF10}", count: 64)) // full-width digit zero
    #expect(throws: UpdateError.malformedManifest("size or sha256 invalid")) {
        try UpdateVerifier(publicKey: key.publicKey).verifyManifest(data, signature: try sign(data, key))
    }
}
