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
        #expect(resolve([:]) == .success(db.resolvingSymlinksInPath().standardizedFileURL))
    }
    @Test func symlinkedOrSpecialMarkerRefusesInsteadOfFallingBackToTheRealDatabase() throws {
        let files = FileManager.default
        let marker = TestIsolation.markerURL(home: home)
        // Dangling symlink: before, fileExists followed it and the process used the real database (fail open).
        try files.createSymbolicLink(at: marker, withDestinationURL: home.appendingPathComponent("nowhere"))
        guard case .failure = resolve([:]) else { Issue.record("dangling marker link must refuse"); return }
        try files.removeItem(at: marker)
        // Symlink to a valid marker text elsewhere: still refused, only a regular file counts.
        let db = try testDB()
        let text = home.appendingPathComponent("marker-text")
        try (db.path + "\n").write(to: text, atomically: true, encoding: .utf8)
        try files.createSymbolicLink(at: marker, withDestinationURL: text)
        guard case .failure(let refusal) = resolve([:]) else { Issue.record("linked marker must refuse"); return }
        #expect(refusal.message.contains("regular file"))
        try files.removeItem(at: marker)
        // A directory (or FIFO) in the marker's place is not read.
        try files.createDirectory(at: marker, withIntermediateDirectories: false)
        guard case .failure = resolve([:]) else { Issue.record("directory marker must refuse"); return }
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

    @Test func productionDirectoryAliasesAreRefused() throws {
        let files = FileManager.default
        let support = TestIsolation.supportDirectory(home: home)
        let database = support.appendingPathComponent("keyloom.sqlite3")
        try Data().write(to: database)
        let alias = home.appendingPathComponent("symlink-to-support")
        try files.createSymbolicLink(at: alias, withDestinationURL: support)
        for path in [alias.appendingPathComponent("keyloom.sqlite3").path,
                     support.deletingLastPathComponent().appendingPathComponent("KEYLOOM/keyloom.sqlite3").path] {
            try mark(path)
            guard case .failure(let refusal) = resolve([:]) else { Issue.record("must refuse \(path)"); continue }
            #expect(refusal.message.contains("real data folder"))
        }
    }

    @Test func latchesCanonicalParentAndRefusesRetargetedAlias() throws {
        let files = FileManager.default
        let first = try testDB()
        let otherFolder = home.appendingPathComponent("other")
        try files.createDirectory(at: otherFolder, withIntermediateDirectories: true)
        try Data().write(to: otherFolder.appendingPathComponent(first.lastPathComponent))
        let alias = home.appendingPathComponent("alias")
        try files.createSymbolicLink(at: alias, withDestinationURL: first.deletingLastPathComponent())
        try mark(alias.appendingPathComponent(first.lastPathComponent).path)
        #expect(resolve([:]) == .success(first.resolvingSymlinksInPath().standardizedFileURL))
        try files.removeItem(at: alias)
        try files.createSymbolicLink(at: alias, withDestinationURL: otherFolder)
        guard case .failure = resolve([:]) else { Issue.record("must refuse after retargeting the parent"); return }
    }

    @Test func hardLinkedDatabaseIsRefused() throws {
        let db = try testDB()
        let alias = home.appendingPathComponent("hardlink.sqlite3")
        try FileManager.default.linkItem(at: db, to: alias)
        try mark(alias.path)
        guard case .failure(let refusal) = resolve([:]) else { Issue.record("must refuse a hard link"); return }
        #expect(refusal.message.contains("separate copy"))
    }
    @Test func conflictingEnvironmentRefusesMatchingIsAccepted() throws {
        let db = try testDB(); try mark(db.path)
        guard case .failure = resolve(["KEYLOOM_DB": "/tmp/other.sqlite3"]) else {
            Issue.record("must refuse a differing KEYLOOM_DB"); return
        }
        #expect(resolve(["KEYLOOM_DB": db.path]) == .success(db.resolvingSymlinksInPath().standardizedFileURL))
    }

    // Latch: a process bound to a test database never switches (beta.3 teardown removed the marker under a live process).
    @Test func refusalBindsNothing() throws {
        try mark("relative")
        guard case .failure = resolve([:]) else { Issue.record("must refuse"); return }
        guard case .failure = resolve([:]) else { Issue.record("must refuse again"); return }
        #expect(!latch.isBound && !latch.isBoundToReal)
        try FileManager.default.removeItem(at: TestIsolation.markerURL(home: home))
        #expect(resolve([:]) == .success(nil))
    }
    // Startup-only (2026-12-27: a preview session wrote a marker under the running login agent, which switched to the
    // preview's 1-snippet database and then refused every reload once the marker was gone).
    @Test func processStartedWithoutMarkerKeepsTheRealDatabase() throws {
        #expect(resolve([:]) == .success(nil))
        #expect(latch.isBoundToReal)
        let db = try testDB(); try mark(db.path) // a valid marker created later is ignored
        #expect(resolve([:]) == .success(nil))
        try mark("relative") // so is an invalid one
        #expect(resolve([:]) == .success(nil))
        #expect(!TestIsolation.isActive(home: home, environment: [:], latch: latch))
        #expect(!latch.isBound)
    }
    @Test func processStartedWithMarkerIsIsolated() throws {
        let db = try testDB(); try mark(db.path)
        #expect(TestIsolation.isActive(home: home, environment: [:], latch: latch))
        #expect(latch.isBound && !latch.isBoundToReal)
    }
    @Test func latchRefusesWhenTheMarkerDisappears() throws {
        let db = try testDB(); try mark(db.path)
        #expect(resolve([:]) == .success(db.resolvingSymlinksInPath().standardizedFileURL))
        try FileManager.default.removeItem(at: TestIsolation.markerURL(home: home))
        guard case .failure = resolve([:]) else { Issue.record("must refuse, not fall back to the real database"); return }
        guard case .failure = resolve(["KEYLOOM_DB": "/tmp/other.sqlite3"]) else { Issue.record("KEYLOOM_DB must not unbind"); return }
        try mark(db.path) // the same marker again is accepted
        #expect(resolve([:]) == .success(db.resolvingSymlinksInPath().standardizedFileURL))
    }
    @Test func latchRefusesAnotherTestDatabase() throws {
        let db = try testDB(); try mark(db.path)
        #expect(resolve([:]) == .success(db.resolvingSymlinksInPath().standardizedFileURL))
        let other = home.appendingPathComponent("test/other.sqlite3")
        FileManager.default.createFile(atPath: other.path, contents: Data())
        try mark(other.path)
        guard case .failure = resolve([:]) else { Issue.record("must refuse a different test database"); return }
    }
}
