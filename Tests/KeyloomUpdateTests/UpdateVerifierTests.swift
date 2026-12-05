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
    #expect(try v.isNewer(m, than: "1.1.9"))
    #expect(try !v.isNewer(m, than: "1.2.0"))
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
    let placeholder = try String(contentsOf: URL(fileURLWithPath: #filePath)
        .deletingLastPathComponent().appendingPathComponent("../../Packaging/update-public-key.txt").standardized,
        encoding: .utf8)
    #expect(throws: UpdateError.noPublicKey) { try UpdateVerifier(publicKeyFile: placeholder) }
    #expect(throws: UpdateError.invalidPublicKey) { try UpdateVerifier(publicKeyFile: "# c\nAAAA\n") }
    let key = Curve25519.Signing.PrivateKey()
    let v = try UpdateVerifier(publicKeyFile: "# comment\n\(key.publicKey.rawRepresentation.base64EncodedString())\n")
    #expect(v.publicKey.rawRepresentation == key.publicKey.rawRepresentation)
}
