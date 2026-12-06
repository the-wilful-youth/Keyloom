import CryptoKit
import Foundation
import Testing
@testable import KeyloomUpdate

// Streaming update transfers (SECURITY_AUDIT RC-S5): caps enforced while reading, temp files owner-only and deleted on
// every failure. Fake byte sources only; no network.

/// Serves `data`, then `filler` bytes forever if `endless`. Counts the bytes handed out; can cancel its own task.
private final class Source: AsyncSequence, @unchecked Sendable {
    typealias Element = UInt8
    let data: [UInt8], endless: Bool, cancelAfter: Int?
    var pulled = 0
    init(_ data: Data, endless: Bool = false, cancelAfter: Int? = nil) {
        self.data = Array(data); self.endless = endless; self.cancelAfter = cancelAfter
    }
    struct AsyncIterator: AsyncIteratorProtocol {
        let source: Source
        mutating func next() async throws -> UInt8? {
            let i = source.pulled
            if let c = source.cancelAfter, i == c { withUnsafeCurrentTask { $0?.cancel() } }
            guard i < source.data.count || source.endless else { return nil }
            source.pulled += 1
            return i < source.data.count ? source.data[i] : 0x41
        }
    }
    func makeAsyncIterator() -> AsyncIterator { AsyncIterator(source: self) }
}

private let artifact = Data((0..<200_000).map { UInt8(truncatingIfNeeded: $0 &* 31) })
private let key = Curve25519.Signing.PrivateKey()
private let verifier = UpdateVerifier(publicKey: key.publicKey)

private func manifest(size: Int = artifact.count, sha: Data = artifact) -> UpdateManifest {
    UpdateManifest(version: "1.2.0", build: 1, minimumSystemVersion: "14.0", url: URL(string: "https://example.invalid/k.zip")!,
                   sha256: SHA256.hash(data: sha).map { String(format: "%02x", $0) }.joined(), size: size,
                   releaseNotes: "", publishedAt: Date(timeIntervalSince1970: 1_800_000_000))
}

private func scratchDir() throws -> URL {
    let d = FileManager.default.temporaryDirectory.appendingPathComponent("keyloom-dl-\(UUID().uuidString)")
    try FileManager.default.createDirectory(at: d, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
    return d
}

private func contents(_ dir: URL) -> [String] { (try? FileManager.default.contentsOfDirectory(atPath: dir.path)) ?? [] }

@Test func successLeavesExactlyTheVerifiedReadOnlyFile() async throws {
    let dir = try scratchDir(); defer { try? FileManager.default.removeItem(at: dir) }
    let file = dir.appendingPathComponent("Keyloom-1.2.0.zip")
    try await verifier.receiveArtifact(Source(artifact), to: file, against: manifest())
    #expect(contents(dir) == ["Keyloom-1.2.0.zip"])
    #expect(try Data(contentsOf: file) == artifact)
    #expect(try FileManager.default.attributesOfItem(atPath: file.path)[.posixPermissions] as? Int == 0o400)
}

@Test func oversizedStreamIsAbortedAtTheSignedSize() async throws {
    let dir = try scratchDir(); defer { try? FileManager.default.removeItem(at: dir) }
    let source = Source(artifact, endless: true) // a server that never stops sending
    await #expect(throws: UpdateError.tooLarge(limit: artifact.count)) {
        try await verifier.receiveArtifact(source, to: dir.appendingPathComponent("a.zip"), against: manifest())
    }
    #expect(source.pulled <= artifact.count + 1) // stopped at the first byte past the cap
    #expect(contents(dir).isEmpty)
}

@Test func declaredSizeMismatchAndChecksumMismatchDeleteTheFile() async throws {
    let dir = try scratchDir(); defer { try? FileManager.default.removeItem(at: dir) }
    let file = dir.appendingPathComponent("a.zip")
    await #expect(throws: UpdateError.sizeMismatch(expected: artifact.count + 10, actual: artifact.count)) { // truncated body
        try await verifier.receiveArtifact(Source(artifact), to: file, against: manifest(size: artifact.count + 10))
    }
    #expect(contents(dir).isEmpty)
    var tampered = artifact; tampered[7] ^= 0xFF
    await #expect {
        try await verifier.receiveArtifact(Source(tampered), to: file, against: manifest())
    } throws: { if case .hashMismatch = $0 as? UpdateError { true } else { false } }
    #expect(contents(dir).isEmpty)
}

@Test func manifestAboveTheGlobalCapIsRefusedBeforeReading() async throws {
    let dir = try scratchDir(); defer { try? FileManager.default.removeItem(at: dir) }
    let source = Source(artifact)
    await #expect(throws: UpdateError.tooLarge(limit: UpdateVerifier.maxArtifactSize)) {
        try await verifier.receiveArtifact(source, to: dir.appendingPathComponent("a.zip"), against: manifest(size: UpdateVerifier.maxArtifactSize + 1))
    }
    #expect(source.pulled == 0 && contents(dir).isEmpty)
}

@Test func cancellationStopsTheTransferAndDeletesTheFile() async throws {
    let dir = try scratchDir(); defer { try? FileManager.default.removeItem(at: dir) }
    let source = Source(artifact, cancelAfter: 1000)
    await #expect(throws: CancellationError.self) {
        try await verifier.receiveArtifact(source, to: dir.appendingPathComponent("a.zip"), against: manifest())
    }
    #expect(source.pulled < artifact.count) // stopped at the next chunk boundary, not at the end
    #expect(contents(dir).isEmpty)
}

@Test func existingFileOrSymlinkIsNeverWrittenThrough() async throws {
    let dir = try scratchDir(); defer { try? FileManager.default.removeItem(at: dir) }
    let target = dir.appendingPathComponent("victim"); try Data("keep".utf8).write(to: target)
    let link = dir.appendingPathComponent("a.zip")
    try FileManager.default.createSymbolicLink(at: link, withDestinationURL: target)
    await #expect(throws: POSIXError.self) { try await verifier.receiveArtifact(Source(artifact), to: link, against: manifest()) }
    #expect(try Data(contentsOf: target) == Data("keep".utf8))
}

@Test func manifestFetchIsCappedWhileStreaming() async throws {
    let endless = Source(Data(), endless: true)
    await #expect(throws: UpdateError.tooLarge(limit: 4096)) { _ = try await UpdateDownload.collect(endless, limit: 4096) }
    #expect(endless.pulled <= 4097)
    #expect(try await UpdateDownload.collect(Source(Data("ok".utf8)), limit: 2) == Data("ok".utf8))
}

@Test func malformedSignedManifestIsRejected() throws {
    for body in [#"{"version":"1.2.0"}"#, "not json", #"{"version":"1.2.0","build":1,"minimumSystemVersion":"14.0","url":"https://x.invalid/a.zip","sha256":"00","size":1,"releaseNotes":"","publishedAt":"2026-01-01T00:00:00Z"}"#] {
        let data = Data(body.utf8)
        let sig = try key.signature(for: data).base64EncodedString()
        #expect { try verifier.verifyManifest(data, signature: sig) } throws: {
            if case .malformedManifest = $0 as? UpdateError { true } else { false }
        }
    }
    #expect(throws: UpdateError.invalidSignatureEncoding) { try verifier.verifyManifest(Data("{}".utf8), signature: "not base64!") }
}
