import CryptoKit
import Foundation
import SQLite3
import Testing
@testable import KeyloomCore
@testable import KeyloomStorage

// Read-only opens never change the file (bytes, schema, mtime), never create it, and writes that migrate keep the
// original. Hand-built v1/v2 databases in temp directories only.

private func freshURL() -> URL {
    FileManager.default.temporaryDirectory.appendingPathComponent("keyloom-ro-\(UUID().uuidString)").appendingPathComponent("keyloom.sqlite3")
}

private func oldDatabase(version: Int, _ extra: String) throws -> URL {
    let url = freshURL()
    try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
    var db: OpaquePointer?
    #expect(sqlite3_open(url.path, &db) == SQLITE_OK)
    defer { sqlite3_close(db) }
    for sql in SnippetStore.migrations.prefix(version) { #expect(sqlite3_exec(db, sql, nil, nil, nil) == SQLITE_OK) }
    var err: UnsafeMutablePointer<CChar>?
    let rc = sqlite3_exec(db, extra + "; PRAGMA user_version = \(version);", nil, nil, &err)
    #expect(rc == SQLITE_OK, "\(err.map { String(cString: $0) } ?? "")")
    return url
}

private let v1Rows = """
    INSERT INTO snippets (id, name, shortcut, content, description, folder, trigger, enabled, created_at, modified_at, revision, device_id, deleted) VALUES
      ('11111111-1111-1111-1111-111111111111', 'Sig', ';sig', 'Best, Ann', 'mail', 'Work', 'immediate', 1, 1000, 2000, 7, 'old', 0),
      ('22222222-2222-2222-2222-222222222222', 'Addr', ';addr', 'Main St 1', NULL, NULL, 'delimiter', 0, 1100, 2100, 2, 'old', 0)
    """

private let v2Rows = """
    INSERT INTO folders (id, name, created_at, modified_at, revision, device_id, deleted) VALUES
      ('AAAAAAAA-0000-0000-0000-000000000001', 'Work', 10, 20, 3, 'dev', 0);
    INSERT INTO snippets (id, name, shortcut, content, description, folder_id, is_template, trigger, enabled, created_at, modified_at, revision, device_id, deleted) VALUES
      ('11111111-1111-1111-1111-111111111111', 'Inv', ';inv', 'Invoice #{counter:invoice}', NULL, 'AAAAAAAA-0000-0000-0000-000000000001', 1, 'immediate', 1, 1, 2, 5, 'dev', 0),
      ('22222222-2222-2222-2222-222222222222', 'Addr', ';addr', 'Main St 1', NULL, NULL, 0, 'delimiter', 1, 1, 2, 1, 'dev', 0);
    INSERT INTO counters VALUES ('invoice', 1041, 5);
    INSERT INTO variables VALUES ('client', 'ACME', 5)
    """

private struct Fingerprint: Equatable {
    let sha256: String, mtime: Date?, schema: Int, siblings: [String]
}

private func fingerprint(_ url: URL) throws -> Fingerprint {
    let data = try Data(contentsOf: url)
    var db: OpaquePointer?
    defer { sqlite3_close(db) }
    sqlite3_open_v2(url.path, &db, SQLITE_OPEN_READONLY, nil)
    var st: OpaquePointer?
    sqlite3_prepare_v2(db, "PRAGMA user_version", -1, &st, nil)
    sqlite3_step(st)
    let schema = Int(sqlite3_column_int64(st, 0))
    sqlite3_finalize(st)
    return Fingerprint(sha256: SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined(),
                       mtime: try FileManager.default.attributesOfItem(atPath: url.path)[.modificationDate] as? Date, schema: schema,
                       siblings: try FileManager.default.contentsOfDirectory(atPath: url.deletingLastPathComponent().path).sorted())
}

private func schemaOf(_ url: URL) -> Int {
    var db: OpaquePointer?
    defer { sqlite3_close(db) }
    sqlite3_open_v2(url.path, &db, SQLITE_OPEN_READONLY, nil)
    var st: OpaquePointer?
    defer { sqlite3_finalize(st) }
    sqlite3_prepare_v2(db, "PRAGMA user_version", -1, &st, nil)
    sqlite3_step(st)
    return Int(sqlite3_column_int64(st, 0))
}

/// Every read API the CLI's read-only commands use, plus a backup (into another directory).
private func exerciseReads(_ url: URL) throws -> (snippets: [Snippet], backup: URL) {
    let store = try SnippetStore(url: url, mode: .readOnly)
    defer { store.close() }
    let all = try store.all()
    _ = try store.all(folder: "Work")
    _ = try store.find(";addr"); _ = try store.find("11111111-1111-1111-1111-111111111111")
    _ = try store.search("main")
    _ = try store.counts(); _ = try store.indexEntries(); _ = try store.snippetBodies([";addr"])
    _ = try store.folders(); _ = try store.counters(); _ = try store.variables(); _ = try store.variableEntries()
    _ = try store.excludedApps(); _ = try store.conflicts(); _ = try store.peers(); _ = try store.syncDeviceName()
    _ = try store.latestLocalSequence()
    _ = try store.exportArchive(variableNames: ["client"], includeCounters: true)
    #expect(throws: StoreError.self) { try store.insert(Snippet(name: "x", shortcut: ";new", content: "x")) } // query_only
    #expect(throws: StoreError.self) { try store.setCounter("c", to: 1) }
    let backup = freshURL()
    try FileManager.default.createDirectory(at: backup.deletingLastPathComponent(), withIntermediateDirectories: true)
    try store.backup(to: backup)
    return (all, backup)
}

@Test(arguments: [1, 2])
func readOnlyOpenLeavesAnOldDatabaseUntouched(version: Int) throws {
    let url = try oldDatabase(version: version, version == 1 ? v1Rows : v2Rows)
    let before = try fingerprint(url)
    let (all, backup) = try exerciseReads(url)
    #expect(try fingerprint(url) == before) // bytes, mtime, schema, no journal/backup copy next to it
    // Reads are mapped through the in-memory upgrade: folder names come back for v1 (`folder` text) and v2 (folder_id).
    #expect(all.map(\.shortcut) == [";addr", version == 1 ? ";sig" : ";inv"])
    #expect(all.last?.folder == "Work")
    // The backup is a copy of the file's own schema, unchanged.
    #expect(schemaOf(backup) == version)
    let info = try SnippetStore.validateBackup(at: backup)
    #expect(info.schema == version && info.snippets == 2 && info.folders == 1)
    #expect((try FileManager.default.attributesOfItem(atPath: backup.path)[.posixPermissions] as? Int) == 0o600)
}

@Test func readOnlyOpenOfACurrentDatabaseChangesNothingAndBackupStillDropsSensitiveVariables() throws {
    let url = freshURL()
    do {
        let s = try SnippetStore(url: url)
        try s.insert(Snippet(name: "a", shortcut: ";a", content: "x", folder: "Work"))
        try s.setVariable("client", to: "ACME")
        try s.setVariable("token", to: "s3cret"); try s.setVariableFlags(name: "token", synced: false, sensitive: true)
    }
    let before = try fingerprint(url)
    let (_, backup) = try exerciseReads(url)
    #expect(try fingerprint(url) == before)
    let copy = try SnippetStore(url: backup, mode: .readOnly)
    #expect(try copy.variableEntries().map(\.name) == ["client"])
}

@Test func scratchCopyAcceptsWritesWithoutTouchingTheFile() throws {
    let url = try oldDatabase(version: 1, v1Rows)
    let before = try fingerprint(url)
    let store = try SnippetStore(url: url, mode: .scratchCopy)
    try store.importSnippets([Snippet(name: "n", shortcut: ";n", content: "x")])
    #expect(try store.all().count == 3)
    store.close()
    #expect(try fingerprint(url) == before)
}

@Test func readOnlyNeverCreatesAMissingDatabase() throws {
    let url = freshURL()
    let dir = url.deletingLastPathComponent()
    #expect(throws: StoreError.self) { try SnippetStore(url: url, mode: .readOnly) }
    #expect(!FileManager.default.fileExists(atPath: dir.path))
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    do {
        _ = try SnippetStore(url: url, mode: .readOnly)
        Issue.record("opened a missing database")
    } catch StoreError.notFound(let m) {
        #expect(m.contains("no database yet"))
    }
    #expect(!FileManager.default.fileExists(atPath: url.path))
    // A dry run with no database checks against an empty one and still creates nothing.
    let scratch = try SnippetStore(url: url, mode: .scratchCopy)
    try scratch.importSnippets([Snippet(name: "n", shortcut: ";n", content: "x")])
    scratch.close()
    #expect(try FileManager.default.contentsOfDirectory(atPath: dir.path).isEmpty)
}

@Test func readOnlyRefusesANewerSchemaWithoutChangingIt() throws {
    let url = try oldDatabase(version: 3, "SELECT 1")
    var db: OpaquePointer?
    sqlite3_open(url.path, &db); sqlite3_exec(db, "PRAGMA user_version = 99", nil, nil, nil); sqlite3_close(db)
    let before = try fingerprint(url)
    #expect(throws: StoreError.newerSchema(found: 99, supported: SnippetStore.schemaVersion)) { try SnippetStore(url: url, mode: .readOnly) }
    #expect(try fingerprint(url) == before)
}

@Test(arguments: [1, 2])
func migrationOnWriteKeepsTheOriginal(version: Int) throws {
    let url = try oldDatabase(version: version, version == 1 ? v1Rows : v2Rows)
    let store = try SnippetStore(url: url)
    let kept = try #require(store.keptBeforeMigration)
    #expect(kept.lastPathComponent.hasPrefix("keyloom.sqlite3.before-v\(SnippetStore.schemaVersion)-"))
    #expect(try store.currentSchemaVersion() == SnippetStore.schemaVersion && store.fileSchemaVersion == SnippetStore.schemaVersion)
    #expect(schemaOf(kept) == version)
    #expect((try FileManager.default.attributesOfItem(atPath: kept.path)[.posixPermissions] as? Int) == 0o600)
    #expect(try SnippetStore.validateBackup(at: kept).snippets == 2)
    if version == 2 { // sensitive-free schema: variables copied as they were
        #expect(try SnippetStore(url: kept, mode: .readOnly).variables() == ["client": "ACME"])
    }
    store.close()
    // Already current: no second copy.
    let again = try SnippetStore(url: url)
    #expect(again.keptBeforeMigration == nil)
    #expect(try FileManager.default.contentsOfDirectory(atPath: url.deletingLastPathComponent().path).filter { $0.contains(".before-v") }.count == 1)
}
