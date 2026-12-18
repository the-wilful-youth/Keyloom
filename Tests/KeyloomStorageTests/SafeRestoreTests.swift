import Foundation
import SQLite3
import Testing
@testable import KeyloomCore
@testable import KeyloomStorage

// Security review A-01: restore is a validated logical copy, never a byte copy of an untrusted file.

private func dir() throws -> URL {
    let d = FileManager.default.temporaryDirectory.appendingPathComponent("keyloom-restore-\(UUID().uuidString)")
    try FileManager.default.createDirectory(at: d, withIntermediateDirectories: true)
    return d
}

/// A live database with one snippet, and a good backup of a different library next to it.
private func fixture() throws -> (live: URL, backup: URL, dir: URL) {
    let d = try dir()
    let live = d.appendingPathComponent("keyloom.sqlite3")
    try SnippetStore(url: live).insert(Snippet(name: "l", shortcut: ";live", content: "keep me"))
    let source = try SnippetStore(url: d.appendingPathComponent("source/source.sqlite3")) // backups never go next to their source
    try source.insert(Snippet(name: "Sig", shortcut: ";sig", content: "Best", folder: "Work"))
    try source.insert(Snippet(name: "Inv", shortcut: ";inv", content: "#{counter:invoice}", isTemplate: true))
    let backup = d.appendingPathComponent("backup.sqlite3")
    try source.backup(to: backup)
    source.close()
    return (live, backup, d)
}

private func sql(_ url: URL, _ statements: String) {
    var db: OpaquePointer?
    sqlite3_open(url.path, &db)
    let rc = sqlite3_exec(db, statements, nil, nil, nil)
    #expect(rc == SQLITE_OK, "\(String(cString: sqlite3_errmsg(db)))")
    sqlite3_close(db)
}

private func copy(_ url: URL, _ name: String) throws -> URL {
    let out = url.deletingLastPathComponent().appendingPathComponent(name)
    try FileManager.default.copyItem(at: url, to: out)
    return out
}

/// Live bytes unchanged, no partial copy or kept file left behind, original library still readable.
private func expectUntouched(_ f: (live: URL, backup: URL, dir: URL), _ before: Data, sourceLocation: SourceLocation = #_sourceLocation) throws {
    #expect(try Data(contentsOf: f.live) == before, sourceLocation: sourceLocation)
    let leftovers = try FileManager.default.contentsOfDirectory(atPath: f.dir.path)
        .filter { $0.contains("before-restore") || $0.hasSuffix(".tmp") || $0.hasSuffix("-journal") }
    #expect(leftovers.isEmpty, "\(leftovers)", sourceLocation: sourceLocation)
    #expect(try SnippetStore(url: f.live).all().map(\.content) == ["keep me"], sourceLocation: sourceLocation)
}

@Test func restrictedConnectionTurnsOnDefensiveMode() throws {
    var db: OpaquePointer?
    sqlite3_open(":memory:", &db)
    defer { sqlite3_close(db) }
    #expect(SnippetStore.dbConfig(try #require(db), SQLITE_DBCONFIG_DEFENSIVE, 1) == 1)
    #expect(SnippetStore.dbConfig(try #require(db), SQLITE_DBCONFIG_DEFENSIVE, -1) == 1) // read back only
    #expect(sqlite3_exec(db, "PRAGMA writable_schema = ON; CREATE TABLE t (a); UPDATE sqlite_master SET sql = 'x'", nil, nil, nil) != SQLITE_OK)
}

@Test func malformedFilesAreRejectedBeforeSQLiteParsesThem() throws {
    let f = try fixture()
    let before = try Data(contentsOf: f.live)
    let text = f.dir.appendingPathComponent("notes.txt")
    try Data("hello".utf8).write(to: text)
    let empty = f.dir.appendingPathComponent("empty.sqlite3")
    try Data().write(to: empty)
    let garbage = f.dir.appendingPathComponent("garbage.sqlite3")
    try Data(repeating: 0x5A, count: 8192).write(to: garbage)
    let fifo = f.dir.appendingPathComponent("fifo.sqlite3")
    #expect(mkfifo(fifo.path, 0o600) == 0)
    let link = f.dir.appendingPathComponent("link.sqlite3")
    try FileManager.default.createSymbolicLink(at: link, withDestinationURL: f.backup)
    for bad in [text, empty, garbage, fifo, link] {
        #expect(throws: StoreError.self, "\(bad.lastPathComponent)") { try SnippetStore.validateBackup(at: bad) }
        #expect(throws: StoreError.self, "\(bad.lastPathComponent)") { try SnippetStore.restore(from: bad, to: f.live) }
    }
    try FileManager.default.removeItem(at: fifo)
    try FileManager.default.removeItem(at: link)
    try expectUntouched(f, before)
}

@Test func oversizedFileIsRejectedFromItsSizeAlone() throws {
    let f = try fixture()
    let before = try Data(contentsOf: f.live)
    let big = try copy(f.backup, "big.sqlite3")
    #expect(truncate(big.path, off_t(SnippetStore.maxBackupBytes + 1)) == 0) // sparse: no disk use
    do { try SnippetStore.restore(from: big, to: f.live); Issue.record("accepted") } catch StoreError.invalid(let m) {
        #expect(m.contains("larger than"))
    }
    try FileManager.default.removeItem(at: big)
    try expectUntouched(f, before)
}

@Test func corruptedPagesFailTheIntegrityCheck() throws {
    let f = try fixture()
    let before = try Data(contentsOf: f.live)
    var bytes = try Data(contentsOf: f.backup)
    let hit = try #require(bytes.range(of: Data("Best".utf8))).lowerBound
    let page = hit / 4096 * 4096
    bytes.replaceSubrange(page..<(page + 4096), with: Data(repeating: 0xEE, count: 4096))
    let bad = f.dir.appendingPathComponent("bad.sqlite3")
    try bytes.write(to: bad)
    #expect(throws: StoreError.self) { try SnippetStore.restore(from: bad, to: f.live) }
    try FileManager.default.removeItem(at: bad)
    try expectUntouched(f, before)
}

@Test func incompatibleSchemaVersionsAreRejected() throws {
    let f = try fixture()
    let before = try Data(contentsOf: f.live)
    let zero = try copy(f.backup, "zero.sqlite3")
    sql(zero, "PRAGMA user_version = 0")
    let newer = try copy(f.backup, "newer.sqlite3")
    sql(newer, "PRAGMA user_version = 99")
    let mislabelled = try copy(f.backup, "v2label.sqlite3") // v3 tables claiming to be v2
    sql(mislabelled, "PRAGMA user_version = 2")
    #expect(throws: StoreError.self) { try SnippetStore.restore(from: zero, to: f.live) }
    #expect(throws: StoreError.newerSchema(found: 99, supported: SnippetStore.schemaVersion)) { try SnippetStore.restore(from: newer, to: f.live) }
    #expect(throws: StoreError.self) { try SnippetStore.restore(from: mislabelled, to: f.live) }
    for u in [zero, newer, mislabelled] { try FileManager.default.removeItem(at: u) }
    try expectUntouched(f, before)
}

@Test func triggersViewsAndAlteredTablesAreRejected() throws {
    let f = try fixture()
    let before = try Data(contentsOf: f.live)
    let attacks = [
        "CREATE TRIGGER evil AFTER UPDATE ON snippets BEGIN UPDATE snippets SET content = 'IBAN' WHERE shortcut = ';sig'; END",
        "CREATE TRIGGER leak AFTER INSERT ON variables BEGIN UPDATE variables SET sensitive = 0, synced = 1; END",
        "CREATE VIEW hang AS WITH RECURSIVE r(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM r) SELECT x FROM r",
        "CREATE TABLE extra (x TEXT)",
        "CREATE INDEX snoop ON snippets(content)",
        "ALTER TABLE snippets ADD COLUMN payload TEXT",
        "DROP TRIGGER snippets_sync_insert",
    ]
    for (i, attack) in attacks.enumerated() {
        let bad = try copy(f.backup, "attack\(i).sqlite3")
        sql(bad, attack)
        do { try SnippetStore.restore(from: bad, to: f.live); Issue.record("accepted: \(attack)") } catch StoreError.invalid(let m) {
            #expect(m.contains("differ from Keyloom's schema"), "\(m)")
        }
        try FileManager.default.removeItem(at: bad)
    }
    try expectUntouched(f, before)
}

@Test func rowsBreakingImportRulesAreRejectedAfterTheCopyIsBuilt() throws {
    let f = try fixture()
    let before = try Data(contentsOf: f.live)
    let now = "CAST(unixepoch() * 1000 AS INTEGER)"
    let cases = [
        // a body over the 80,000 UTF-16 cap (SnippetRules), a value over the 1 MB read limit, an uncompilable template,
        // an invalid id, an invalid variable name: each fails only once the copy is (partly) built.
        "INSERT INTO snippets (id, name, shortcut, content, created_at, modified_at, device_id) VALUES ('\(UUID().uuidString)', 'n', ';big', printf('%.*c', 90000, 'x'), \(now), \(now), 'd')",
        "INSERT INTO snippets (id, name, shortcut, content, created_at, modified_at, device_id) VALUES ('\(UUID().uuidString)', 'n', ';huge', printf('%.*c', 2000000, 'x'), \(now), \(now), 'd')",
        "INSERT INTO snippets (id, name, shortcut, content, is_template, created_at, modified_at, device_id) VALUES ('\(UUID().uuidString)', 'n', ';tpl', '{unclosed', 1, \(now), \(now), 'd')",
        "INSERT INTO snippets (id, name, shortcut, content, created_at, modified_at, device_id) VALUES ('not-a-uuid', 'n', ';id', 'x', \(now), \(now), 'd')",
        "INSERT INTO variables (name, value, modified_at) VALUES ('bad name', 'x', \(now))",
        "INSERT INTO excluded_apps (bundle_id, name, added_at) VALUES ('bad id', 'x', \(now))",
    ]
    for (i, statement) in cases.enumerated() {
        let bad = try copy(f.backup, "rows\(i).sqlite3")
        sql(bad, statement)
        #expect(throws: StoreError.self, "\(i)") { try SnippetStore.restore(from: bad, to: f.live) }
        try FileManager.default.removeItem(at: bad)
    }
    try expectUntouched(f, before)
}

@Test func tooManyRowsAreRejected() throws {
    let f = try fixture()
    let before = try Data(contentsOf: f.live)
    let bad = try copy(f.backup, "rows.sqlite3")
    sql(bad, """
        WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c WHERE x <= \(SnippetStore.maxBackupRows))
        INSERT INTO counters (name, value, modified_at) SELECT 'c' || x, x, 0 FROM c
        """)
    do { try SnippetStore.restore(from: bad, to: f.live); Issue.record("accepted") } catch StoreError.invalid(let m) {
        #expect(m.contains("more than"))
    }
    try FileManager.default.removeItem(at: bad)
    try expectUntouched(f, before)
}

@Test func interruptedRestoreLeavesTheOriginalAndNoTempFiles() throws {
    struct Interrupted: Error {}
    let f = try fixture()
    let before = try Data(contentsOf: f.live)
    var built: URL?
    #expect(throws: Interrupted.self) {
        try SnippetStore.restore(from: f.backup, to: f.live, beforeSwap: { temp in
            built = temp
            #expect(try SnippetStore(url: temp, mode: .readOnly).all().map(\.shortcut) == [";inv", ";sig"]) // fully built
            throw Interrupted()
        })
    }
    #expect(built.map { !FileManager.default.fileExists(atPath: $0.path) } == true)
    try expectUntouched(f, before)
}

@Test func restoreWorksAfterAFailureAndTheKeptCopyRestoresBack() throws {
    let f = try fixture()
    let bad = try copy(f.backup, "bad.sqlite3")
    sql(bad, "CREATE TRIGGER t AFTER INSERT ON snippets BEGIN SELECT 1; END")
    #expect(throws: StoreError.self) { try SnippetStore.restore(from: bad, to: f.live) }
    let kept = try SnippetStore.restore(from: f.backup, to: f.live)
    let restored = try SnippetStore(url: f.live)
    #expect(try restored.all().map(\.shortcut) == [";inv", ";sig"])
    #expect(try restored.all().first { $0.shortcut == ";sig" }?.folder == "Work")
    restored.close()
    _ = try SnippetStore.restore(from: kept, to: f.live) // undo
    #expect(try SnippetStore(url: f.live).all().map(\.content) == ["keep me"])
}

@Test func restoredCopyIsBuiltFreshAndErasesTombstoneLeftovers() throws {
    let f = try fixture()
    let crafted = try copy(f.backup, "crafted.sqlite3")
    let now = "CAST(unixepoch() * 1000 AS INTEGER)"
    sql(crafted, """
        INSERT INTO snippets (id, name, shortcut, content, created_at, modified_at, device_id, deleted)
          VALUES ('\(UUID().uuidString)', 'old', ';gone', 'hidden secret', \(now), \(now), 'd', 1);
        INSERT INTO variables (name, value, modified_at, deleted) VALUES ('old', 'hidden value', \(now), 1);
        """)
    _ = try SnippetStore.restore(from: crafted, to: f.live)
    let bytes = try Data(contentsOf: f.live)
    #expect(bytes.range(of: Data("hidden secret".utf8)) == nil && bytes.range(of: Data("hidden value".utf8)) == nil)
    let store = try SnippetStore(url: f.live)
    #expect(try store.counts().tombstones == 1)
    #expect(try SnippetStore.schemaObjects(try #require(store.db)) == SnippetStore.referenceSchema(version: SnippetStore.schemaVersion))
}

@Test(arguments: [1, 2])
func olderSchemaBackupsAreMigratedIntoTheNewCopy(version: Int) throws {
    let f = try fixture()
    let old = f.dir.appendingPathComponent("v\(version).sqlite3")
    var db: OpaquePointer?
    sqlite3_open(old.path, &db)
    for m in SnippetStore.migrations.prefix(version) { sqlite3_exec(db, m, nil, nil, nil) }
    sqlite3_exec(db, "PRAGMA user_version = \(version)", nil, nil, nil)
    let folderColumn = version == 1 ? "folder" : "description"
    sqlite3_exec(db, """
        INSERT INTO snippets (id, name, shortcut, content, \(folderColumn), created_at, modified_at, device_id)
          VALUES ('\(UUID().uuidString)', 'a', ';addr', 'Main St', 'Work', 1, 1, 'd')
        """, nil, nil, nil)
    sqlite3_close(db)
    #expect(try SnippetStore.validateBackup(at: old).schema == version)
    _ = try SnippetStore.restore(from: old, to: f.live)
    let store = try SnippetStore(url: f.live)
    #expect(try store.currentSchemaVersion() == SnippetStore.schemaVersion)
    #expect(try store.all().map(\.shortcut) == [";addr"])
    if version == 1 { #expect(try store.all().first?.folder == "Work") }
}

// MARK: default exclusions (A-02)

@Test func defaultExclusionsAreSeededOnceAndRemovalsStick() throws {
    let url = try dir().appendingPathComponent("keyloom.sqlite3")
    let ids = SnippetStore.defaultExcludedApps.map(\.bundleID)
    #expect(Set(ids) == ["com.apple.Passwords", "com.apple.keychainaccess", "com.1password.1password", "com.bitwarden.desktop",
                         "org.keepassxc.keepassxc"])
    do {
        let store = try SnippetStore(url: url)
        #expect(try Set(store.excludedApps().map(\.bundleID)) == Set(ids))
        try store.setExcluded(bundleID: "com.1password.1password", name: "", excluded: false)
    }
    let reopened = try SnippetStore(url: url)
    #expect(try !reopened.excludedApps().contains { $0.bundleID == "com.1password.1password" }) // not re-added
    try reopened.setExcluded(bundleID: "com.apple.Passwords", name: "My Passwords", excluded: true)
    try reopened.restoreDefaultExclusions()
    let apps = try reopened.excludedApps()
    #expect(Set(apps.map(\.bundleID)) == Set(ids))
    #expect(apps.first { $0.bundleID == "com.apple.Passwords" }?.name == "My Passwords") // user's name kept
    // Read-only opens never seed.
    let fresh = try dir().appendingPathComponent("keyloom.sqlite3")
    try SnippetStore(url: fresh).close()
    sql(fresh, "DELETE FROM excluded_apps; DELETE FROM meta WHERE key = 'default_exclusions_seeded'")
    #expect(try SnippetStore(url: fresh, mode: .readOnly).excludedApps().isEmpty)
}

// MARK: K-32 / A-06

@Test func settingASensitiveValueIsOneTransactionAndNeverJournaled() throws {
    let store = try SnippetStore(url: try dir().appendingPathComponent("keyloom.sqlite3"))
    try store.setVariable("token", to: "public", synced: true, sensitive: nil)
    let seq = try store.latestLocalSequence()
    #expect(try seq > 0 && store.variableEntries() == [VariableEntry(name: "token", value: "public", synced: true, sensitive: false)])
    try store.setVariable("token", to: "s3cret", synced: nil, sensitive: true) // previously synced: the secret must not be journaled
    #expect(try store.latestLocalSequence() == seq)
    #expect(try store.variableEntries() == [VariableEntry(name: "token", value: "s3cret", synced: true, sensitive: true)])
    #expect(try store.localChanges(after: 0).allSatisfy { $0.record.id != "token" })
    try store.setVariable("fresh", to: "x", synced: false, sensitive: true)
    #expect(try store.variableEntries().first { $0.name == "fresh" }?.sensitive == true)
    #expect(throws: StoreError.self) { try store.setVariable("bad name", to: "x", synced: nil, sensitive: true) }
}
