import CryptoKit
import Foundation
import Testing
@testable import KeyloomAppModel

// The daily background check (UpdateChecker.checkIfDue): at most one network check a day, none when turned off,
// a found update downloaded and verified quietly, everything else silent. No real network.

private let key = Curve25519.Signing.PrivateKey()
private let zip = Data("zip".utf8)

private final class Clock: @unchecked Sendable { var now = ISO8601DateFormatter().date(from: "2027-01-01T09:00:00Z")! }
private final class Requests: @unchecked Sendable { var count = 0 }

private func release(_ version: String) -> FakeRelease {
    let hash = SHA256.hash(data: zip).map { String(format: "%02x", $0) }.joined()
    let m = Data("""
        {"version":"\(version)","build":1,"minimumSystemVersion":"14.0","url":"https://example.com/k.zip",\
        "sha256":"\(hash)","size":\(zip.count),"releaseNotes":"Notes","publishedAt":"2026-12-01T00:00:00Z"}
        """.utf8)
    return FakeRelease(tag: "v" + version, manifest: m, signature: Data(try! key.signature(for: m).base64EncodedString().utf8))
}

@MainActor
private func checker(_ releases: [FakeRelease], defaults: UserDefaults, clock: Clock, requests: Requests) -> UpdateChecker {
    UpdateChecker(publicKeyFile: key.publicKey.rawRepresentation.base64EncodedString(), currentVersion: "1.2.0",
                  systemVersion: OperatingSystemVersion(majorVersion: 15, minorVersion: 0, patchVersion: 0),
                  defaults: defaults, now: { clock.now },
                  fetch: fakeGitHub(releases) { _ in requests.count += 1 },
                  download: { _ in
                      let f = FileManager.default.temporaryDirectory.appendingPathComponent("dl-\(UUID().uuidString)")
                      try zip.write(to: f)
                      return f
                  })
}

@MainActor @Test func dailyCheckDownloadsAFoundUpdateAndThenWaitsADay() async {
    let d = UserDefaults(suiteName: "keyloom-test-\(UUID().uuidString)")!
    let clock = Clock(), requests = Requests()
    let u = checker([release("1.2.1")], defaults: d, clock: clock, requests: requests)

    #expect(await u.checkIfDue())
    guard case .downloaded(let file) = u.state else { Issue.record("not downloaded: \(u.state)"); return }
    defer { try? FileManager.default.removeItem(at: file.deletingLastPathComponent()) }
    #expect(u.offered?.version == "1.2.1" && u.offered?.notes == "Notes")
    #expect(!(await u.checkIfDue())) // a waiting download blocks further checks

    u.reset()
    let afterFirst = requests.count
    clock.now += 23 * 3600
    #expect(!(await u.checkIfDue()))
    #expect(requests.count == afterFirst) // within a day: no network at all
    clock.now += 3600
    #expect(await u.checkIfDue())
    #expect(requests.count > afterFirst)
}

@MainActor @Test func dailyCheckIsSilentWhenUpToDateAndOffWhenTurnedOff() async {
    let clock = Clock(), requests = Requests()
    let upToDate = checker([release("1.2.0")], defaults: UserDefaults(suiteName: "keyloom-test-\(UUID().uuidString)")!,
                           clock: clock, requests: requests)
    #expect(!(await upToDate.checkIfDue()))
    #expect(upToDate.state == .idle && upToDate.offered == nil)

    let off = UserDefaults(suiteName: "keyloom-test-\(UUID().uuidString)")!
    off.set(false, forKey: UpdateChecker.automaticChecksKey)
    let before = requests.count
    #expect(!(await checker([release("1.2.1")], defaults: off, clock: clock, requests: requests).checkIfDue()))
    #expect(requests.count == before)
}

@MainActor @Test func dailyCheckRunsAgainAfterTheClockWasSetBack() async {
    let d = UserDefaults(suiteName: "keyloom-test-\(UUID().uuidString)")!
    let clock = Clock(), requests = Requests()
    d.set(clock.now + 30 * 24 * 3600, forKey: UpdateChecker.lastCheckKey) // recorded under a clock far in the future
    #expect(!(await checker([release("1.2.0")], defaults: d, clock: clock, requests: requests).checkIfDue()))
    #expect(requests.count > 0)
}
