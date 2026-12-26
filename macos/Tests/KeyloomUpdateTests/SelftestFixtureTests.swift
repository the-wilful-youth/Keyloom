import Foundation
import Testing
import KeyloomUpdate

// Driven by Scripts/update-signing-selftest.sh, which signs the fixtures with Scripts/release-sign-manifest.swift and a
// DISPOSABLE key. Skipped in normal `Scripts/test.sh` runs (no env var). Uses only the public KeyloomUpdate API.
private let fixtureDir = ProcessInfo.processInfo.environment["KEYLOOM_UPD_SELFTEST_DIR"]

@Test(.enabled(if: fixtureDir != nil, "run via Scripts/update-signing-selftest.sh"))
func signedFixtureSelftest() throws {
    let dir = URL(fileURLWithPath: fixtureDir!)
    func data(_ name: String) throws -> Data { try Data(contentsOf: dir.appendingPathComponent(name)) }
    func text(_ name: String) throws -> String { String(decoding: try data(name), as: UTF8.self) }
    func ok(_ label: String) { print("SELFTEST ok   \(label)") }
    func rejects(_ label: String, _ expected: (UpdateError) -> Bool, _ body: () throws -> Void) {
        do { try body(); Issue.record("\(label): accepted") }
        catch let e as UpdateError where expected(e) { ok(label) }
        catch { Issue.record("\(label): unexpected \(error)") }
    }

    // The exact public-key file format UpdateChecker.bundledPublicKey() hands to the verifier.
    let v = try UpdateVerifier(publicKeyFile: try text("keys/keyloom-update-public-key.b64"))
    func verified(_ name: String) throws -> UpdateManifest { try v.verifyManifest(data(name), signature: text(name + ".sig")) }
    let artifact = dir.appendingPathComponent("artifact.zip")

    // 1. Valid signature, offered, artifact matches.
    let m = try verified("manifest.json")
    let policy = UpdatePolicy(currentVersion: "0.9.0", now: Date())
    let (decision, record) = try policy.evaluate(m)
    #expect(decision == .offer && record != nil)
    try v.verifyArtifact(at: artifact, against: m)
    ok("valid signature accepted, offered, artifact sha256+size verified")

    // 2. Invalid signatures.
    rejects("signature from another key rejected", { $0 == .badSignature }) {
        _ = try v.verifyManifest(data("manifest.json"), signature: text("wrongkey.json.sig"))
    }
    var sig = Data(base64Encoded: try text("manifest.json.sig").trimmingCharacters(in: .whitespacesAndNewlines))!
    sig[10] ^= 0x01
    rejects("bit-flipped signature rejected", { $0 == .badSignature }) {
        _ = try v.verifyManifest(data("manifest.json"), signature: sig.base64EncodedString())
    }

    // 3. Tampered manifest fields (signature over exact bytes).
    let raw = try text("manifest.json")
    for (field, from, to) in [("version", "\"1.0.0\"", "\"9.0.0\""), ("size", "\"size\":\(m.size)", "\"size\":\(m.size + 1)"),
                              ("sha256", m.sha256, String(repeating: "0", count: 64))] {
        #expect(raw.contains(from), "fixture lacks \(from)")
        rejects("tampered \(field) rejected", { $0 == .badSignature }) {
            _ = try v.verifyManifest(Data(raw.replacingOccurrences(of: from, with: to).utf8), signature: text("manifest.json.sig"))
        }
    }

    // 4. Tampered artifact (same size, one byte changed) and declared-size mismatches.
    rejects("tampered artifact rejected (checksum)", { if case .hashMismatch = $0 { true } else { false } }) {
        try v.verifyArtifact(at: dir.appendingPathComponent("artifact-tampered.zip"), against: m)
    }
    rejects("artifact longer than declared size rejected", { $0 == .sizeMismatch(expected: m.size, actual: m.size + 1) }) {
        try v.verifyArtifact(at: dir.appendingPathComponent("artifact-long.zip"), against: m)
    }
    let wrongSize = try verified("size-mismatch.json")
    rejects("signed manifest declaring the wrong size rejected", { $0 == .sizeMismatch(expected: m.size + 1, actual: m.size) }) {
        try v.verifyArtifact(at: artifact, against: wrongSize)
    }

    // 5. Replay: an older, validly signed manifest after the newer one was recorded.
    let floor: [UpdatePolicy.Channel: UpdateRecord] = [.stable: record!]
    let older = try verified("older.json")
    rejects("replayed older manifest rejected", { $0 == .staleManifest }) {
        _ = try UpdatePolicy(currentVersion: "0.9.0", lastAccepted: floor, now: Date()).evaluate(older)
    }

    // 6. Downgrade: newer publishedAt, lower version than running -> never offered.
    let down = try verified("downgrade.json")
    #expect(try UpdatePolicy(currentVersion: "1.0.0", lastAccepted: floor, now: Date()).evaluate(down).0 == .notNewer)
    ok("downgrade not offered")

    // 7. Expired.
    rejects("expired manifest rejected", { if case .expired = $0 { true } else { false } }) {
        _ = try UpdatePolicy(currentVersion: "0.9.0", now: m.expiresAt!.addingTimeInterval(1)).evaluate(m)
    }

    // 8. Beta channel: 1.0.0-beta.1 ignored without opt-in, offered with it, and outranked by 1.0.0.
    let beta = try verified("beta.json")
    #expect(try UpdatePolicy(currentVersion: "0.9.0", now: Date()).evaluate(beta).0 == .ignoredPrerelease)
    #expect(try UpdatePolicy(currentVersion: "0.9.0", includePrereleases: true, now: Date()).evaluate(beta).0 == .offer)
    #expect(try UpdatePolicy(currentVersion: "1.0.0-beta.1", now: Date()).evaluate(m).0 == .offer)
    ok("beta 1.0.0-beta.1: ignored without opt-in, offered with it; 1.0.0 supersedes it")
}
