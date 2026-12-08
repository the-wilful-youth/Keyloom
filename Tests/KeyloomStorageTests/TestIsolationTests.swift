import Foundation
import Testing
@testable import KeyloomStorage

/// Fail-closed test-database isolation (beta.2 test-isolation incident). Temp home directories only.
@Suite struct TestIsolationTests {
    let home: URL
    init() throws {
        home = FileManager.default.temporaryDirectory.appendingPathComponent("iso-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: TestIsolation.supportDirectory(home: home), withIntermediateDirectories: true)
    }
    func mark(_ text: String) throws { try text.write(to: TestIsolation.markerURL(home: home), atomically: true, encoding: .utf8) }
    func testDB() throws -> URL {
        let url = home.appendingPathComponent("test/keyloom.sqlite3")
        try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        FileManager.default.createFile(atPath: url.path, contents: Data())
        return url
    }

    @Test func noMarkerMeansNormalBehaviour() {
        #expect(TestIsolation.resolve(home: home, environment: [:]) == .success(nil))
    }
    @Test func validMarkerSelectsTheTestDatabaseWithoutEnvironment() throws {
        let db = try testDB(); try mark(db.path + "\n")
        #expect(TestIsolation.resolve(home: home, environment: [:]) == .success(db.standardizedFileURL))
    }
    @Test func missingTestDatabaseRefuses() throws {
        try mark(home.appendingPathComponent("gone/keyloom.sqlite3").path)
        guard case .failure = TestIsolation.resolve(home: home, environment: [:]) else { Issue.record("must refuse"); return }
    }
    @Test func relativeEmptyOrRealPathRefuses() throws {
        for text in ["", "relative/keyloom.sqlite3",
                     TestIsolation.supportDirectory(home: home).appendingPathComponent("keyloom.sqlite3").path] {
            try mark(text)
            guard case .failure = TestIsolation.resolve(home: home, environment: [:]) else { Issue.record("must refuse \(text)"); continue }
        }
    }
    @Test func conflictingEnvironmentRefusesMatchingIsAccepted() throws {
        let db = try testDB(); try mark(db.path)
        guard case .failure = TestIsolation.resolve(home: home, environment: ["KEYLOOM_DB": "/tmp/other.sqlite3"]) else {
            Issue.record("must refuse a differing KEYLOOM_DB"); return
        }
        #expect(TestIsolation.resolve(home: home, environment: ["KEYLOOM_DB": db.path]) == .success(db.standardizedFileURL))
    }
}
