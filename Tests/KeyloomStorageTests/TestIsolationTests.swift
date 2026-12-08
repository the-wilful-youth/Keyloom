import Foundation
import Testing
@testable import KeyloomStorage

/// Fail-closed test-database isolation (beta.2 test-isolation incident). Temp home directories only.
@Suite struct TestIsolationTests {
    let home: URL
    let latch = TestIsolation.Latch() // fresh per test: never binds the process-wide latch
    init() throws {
        home = FileManager.default.temporaryDirectory.appendingPathComponent("iso-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: TestIsolation.supportDirectory(home: home), withIntermediateDirectories: true)
    }
    func resolve(_ environment: [String: String]) -> Result<URL?, TestIsolation.Refusal> {
        TestIsolation.resolve(home: home, environment: environment, latch: latch)
    }
    func mark(_ text: String) throws { try text.write(to: TestIsolation.markerURL(home: home), atomically: true, encoding: .utf8) }
    func testDB() throws -> URL {
        let url = home.appendingPathComponent("test/keyloom.sqlite3")
        try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        FileManager.default.createFile(atPath: url.path, contents: Data())
        return url
    }

    @Test func noMarkerMeansNormalBehaviour() {
        #expect(resolve([:]) == .success(nil))
    }
    @Test func validMarkerSelectsTheTestDatabaseWithoutEnvironment() throws {
        let db = try testDB(); try mark(db.path + "\n")
        #expect(resolve([:]) == .success(db.standardizedFileURL))
    }
    @Test func missingTestDatabaseRefuses() throws {
        try mark(home.appendingPathComponent("gone/keyloom.sqlite3").path)
        guard case .failure = resolve([:]) else { Issue.record("must refuse"); return }
    }
    @Test func relativeEmptyOrRealPathRefuses() throws {
        for text in ["", "relative/keyloom.sqlite3",
                     TestIsolation.supportDirectory(home: home).appendingPathComponent("keyloom.sqlite3").path] {
            try mark(text)
            guard case .failure = resolve([:]) else { Issue.record("must refuse \(text)"); continue }
        }
    }
    @Test func conflictingEnvironmentRefusesMatchingIsAccepted() throws {
        let db = try testDB(); try mark(db.path)
        guard case .failure = resolve(["KEYLOOM_DB": "/tmp/other.sqlite3"]) else {
            Issue.record("must refuse a differing KEYLOOM_DB"); return
        }
        #expect(resolve(["KEYLOOM_DB": db.path]) == .success(db.standardizedFileURL))
    }

    // Latch: a process bound to a test database never switches (beta.3 teardown removed the marker under a live process).
    @Test func latchNeverBoundStaysUnchanged() throws {
        for _ in 0..<3 { #expect(resolve([:]) == .success(nil)) }
        try mark("relative") // a refusal doesn't bind either
        guard case .failure = resolve([:]) else { Issue.record("must refuse"); return }
        try FileManager.default.removeItem(at: TestIsolation.markerURL(home: home))
        #expect(resolve([:]) == .success(nil))
    }
    @Test func latchRefusesWhenTheMarkerDisappears() throws {
        let db = try testDB(); try mark(db.path)
        #expect(resolve([:]) == .success(db.standardizedFileURL))
        try FileManager.default.removeItem(at: TestIsolation.markerURL(home: home))
        guard case .failure = resolve([:]) else { Issue.record("must refuse, not fall back to the real database"); return }
        guard case .failure = resolve(["KEYLOOM_DB": "/tmp/other.sqlite3"]) else { Issue.record("KEYLOOM_DB must not unbind"); return }
        try mark(db.path) // the same marker again is accepted
        #expect(resolve([:]) == .success(db.standardizedFileURL))
    }
    @Test func latchRefusesAnotherTestDatabase() throws {
        let db = try testDB(); try mark(db.path)
        #expect(resolve([:]) == .success(db.standardizedFileURL))
        let other = home.appendingPathComponent("test/other.sqlite3")
        FileManager.default.createFile(atPath: other.path, contents: Data())
        try mark(other.path)
        guard case .failure = resolve([:]) else { Issue.record("must refuse a different test database"); return }
    }
}
