import Foundation
import SQLite3
import Testing
@testable import KeyloomCore
@testable import KeyloomStorage

/// Each test gets its own directory under the temp dir.
private func tempDB(_ name: String = #function) -> URL {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent("keyloom-tests-\(UUID().uuidString)")
    return dir.appendingPathComponent("keyloom.sqlite3")
}

private func snip(_ shortcut: String, _ content: String = "body", trigger: Trigger = .immediate) -> Snippet {
    Snippet(name: "n \(shortcut)", shortcut: shortcut, content: content, trigger: trigger)
}

@Test func createsWithOwnerOnlyPermissionsAndSchema() throws {
    let url = tempDB()
    let store = try SnippetStore(url: url)
    #expect(try store.currentSchemaVersion() == SnippetStore.schemaVersion)
    #expect(!store.deviceID.isEmpty)
    let fileMode = try FileManager.default.attributesOfItem(atPath: url.path)[.posixPermissions] as? Int
    let dirMode = try FileManager.default.attributesOfItem(atPath: url.deletingLastPathComponent().path)[.posixPermissions] as? Int
    #expect(fileMode == 0o600)
    #expect(dirMode == 0o700)
    store.close()
    // reopening is idempotent and keeps the device id
    let again = try SnippetStore(url: url)
    #expect(again.deviceID == store.deviceID)
}

@Test func crudRoundTripWithUnicodeAndMultiline() throws {
    let store = try SnippetStore(url: tempDB())
    let s = Snippet(name: "Signature ✍️", shortcut: ";sig", content: "Best,\nAnu 👩🏽‍💻\n\ttab", description: "d", folder: "Work")
    try store.insert(s)
    let got = try #require(try store.find(";sig"))
    #expect(got.content == s.content && got.name == s.name && got.folder == "Work" && got.revision == 1)
    #expect(try store.find(s.id.uuidString)?.shortcut == ";sig")

    var edited = got
    edited.content = "changed"
    let saved = try store.update(edited)
    #expect(saved.revision == 2)
    #expect(try store.find(";sig")?.content == "changed")

    try store.delete(id: s.id)
    #expect(try store.find(";sig") == nil)
    #expect(try store.counts().tombstones == 1)
    // the shortcut is free again after deletion
    try store.insert(snip(";sig"))
}

@Test func deletedContentIsErasedFromTheRow() throws {
    let url = tempDB()
    let store = try SnippetStore(url: url)
    let s = Snippet(name: "secret-name", shortcut: "/pw", content: "very-secret-content")
    try store.insert(s)
    try store.delete(id: s.id)
    store.close()
    let bytes = try Data(contentsOf: url)
    #expect(bytes.range(of: Data("very-secret-content".utf8)) == nil)  // secure_delete + tombstone erase
    #expect(bytes.range(of: Data("secret-name".utf8)) == nil)
}

@Test func duplicateAndUnreachableShortcutsAreRejected() throws {
    let store = try SnippetStore(url: tempDB())
    try store.insert(snip("/email"))
    #expect(throws: StoreError.self) { try store.insert(snip("/email")) }
    #expect(throws: StoreError.self) { try store.insert(snip("/email", trigger: .delimiter)) }
    #expect(throws: StoreError.self) { try store.insert(snip("/e")) }          // fires inside /email
    try store.insert(snip("/e", trigger: .delimiter))                          // delimiter: fine
    try store.insert(snip("mail"))                                             // suffix: longest wins
    #expect(try store.all().count == 3)
}

@Test func invalidSnippetsAreRejected() throws {
    let store = try SnippetStore(url: tempDB())
    #expect(throws: StoreError.self) { try store.insert(snip("has space")) }
    #expect(throws: StoreError.self) { try store.insert(snip("/x", "")) }
    #expect(throws: StoreError.self) { try store.insert(snip("/x", String(repeating: "a", count: SnippetRules.maxContentLength + 1))) }
    #expect(try store.counts().live == 0)
}

@Test func disabledSnippetsAreNotIndexed() throws {
    let store = try SnippetStore(url: tempDB())
    var a = snip("/a"); a.enabled = false
    try store.insert(a)
    try store.insert(snip("/b", trigger: .delimiter))
    let entries = try store.indexEntries()
    #expect(entries.map(\.shortcut) == ["/b"])
    #expect(entries.first?.trigger == .delimiter)
    #expect(try store.counts().live == 2 && store.counts().enabled == 1)
}

@Test func searchIsCaseInsensitiveAndEscapesWildcards() throws {
    let store = try SnippetStore(url: tempDB())
    try store.insert(Snippet(name: "Address", shortcut: "/addr", content: "221B Baker St"))
    try store.insert(Snippet(name: "Percent", shortcut: "/pct", content: "100% sure"))
    try store.insert(Snippet(name: "Other", shortcut: "/o", content: "100 sure"))
    #expect(try store.search("baker").map(\.shortcut) == ["/addr"])
    #expect(try store.search("0%").map(\.shortcut) == ["/pct"])   // % is literal
    #expect(try store.search("_").isEmpty)                         // _ is literal
}

@Test func optimisticConcurrencyDetectsLostUpdates() throws {
    let url = tempDB()
    let a = try SnippetStore(url: url), b = try SnippetStore(url: url)
    try a.insert(snip("/c", "v1"))
    var fromA = try #require(try a.find("/c")), fromB = try #require(try b.find("/c"))
    fromA.content = "A"; fromB.content = "B"
    try a.update(fromA)
    #expect(throws: StoreError.self) { try b.update(fromB) }       // B edited a stale revision
    #expect(try b.find("/c")?.content == "A")
}

@Test func concurrentWritersFromManyConnectionsAllCommit() async throws {
    let url = tempDB()
    _ = try SnippetStore(url: url) // create + migrate once
    try await withThrowingTaskGroup(of: Void.self) { group in
        for w in 0..<8 {
            group.addTask {
                let s = try SnippetStore(url: url)
                for i in 0..<25 { try s.insert(snip(String(format: ";w%dx%02d", w, i))) }
            }
        }
        try await group.waitForAll()
    }
    #expect(try SnippetStore(url: url).counts().live == 200)
}

@Test func importIsAllOrNothing() throws {
    let store = try SnippetStore(url: tempDB())
    try store.insert(snip("/exists"))
    // one bad entry (conflicts with an existing shortcut) rejects the whole batch
    #expect(throws: StoreError.self) { try store.importSnippets([snip("/new1"), snip("/exists")]) }
    #expect(throws: StoreError.self) { try store.importSnippets([snip("/new1"), snip("/new1")]) }
    #expect(throws: StoreError.self) { try store.importSnippets([snip("/new1"), snip("bad shortcut")]) }
    let dupID = snip("/new2")
    #expect(throws: StoreError.self) { try store.importSnippets([dupID, Snippet(id: dupID.id, name: "x", shortcut: "/new3", content: "x")]) }
    #expect(try store.counts().live == 1)
    try store.importSnippets([snip("/new1"), snip("/new2", "multi\nline")])
    #expect(try store.counts().live == 3)
    #expect(try store.find("/new2")?.content == "multi\nline")
}

@Test func corruptDatabaseIsDetectedAndSalvageable() throws {
    // garbage file
    let garbage = tempDB()
    try FileManager.default.createDirectory(at: garbage.deletingLastPathComponent(), withIntermediateDirectories: true)
    try Data(repeating: 0x5A, count: 8192).write(to: garbage)
    #expect { try SnippetStore(url: garbage) } throws: { e in
        if case StoreError.corrupt = e { return true } else { return false }
    }

    // valid database with a damaged page: salvage recovers what it can read
    let url = tempDB()
    let store = try SnippetStore(url: url)
    try store.importSnippets((0..<300).map { snip(String(format: ";s%04d", $0), String(repeating: "x", count: 200)) })
    store.close()
    var bytes = try Data(contentsOf: url)
    let page = 4096
    #expect(bytes.count > page * 6)
    // damage a leaf page (page 2 is the table root; damaging it makes content unrecoverable, documented)
    bytes.replaceSubrange((page * 6)..<(page * 7), with: Data(repeating: 0xFF, count: page))
    try bytes.write(to: url)
    #expect(throws: StoreError.self) { try SnippetStore(url: url) }
    let saved = SnippetStore.salvage(from: url)
    #expect(saved.count > 250 && saved.count <= 300)
    #expect(Set(saved.map(\.id)).count == saved.count)
}

@Test func newerSchemaIsRefused() throws {
    let url = tempDB()
    try SnippetStore(url: url).close()
    var db: OpaquePointer?
    sqlite3_open(url.path, &db)
    sqlite3_exec(db, "PRAGMA user_version = 99", nil, nil, nil)
    sqlite3_close(db)
    #expect(throws: StoreError.newerSchema(found: 99, supported: SnippetStore.schemaVersion)) { try SnippetStore(url: url) }
}

@Test func persistsAcrossReopen() throws {
    let url = tempDB()
    try SnippetStore(url: url).insert(snip("/persist", "still here"))
    #expect(try SnippetStore(url: url).indexEntries().first?.expansion == "still here")
}

@Test func indexLoadAt10kSnippetsIsFast() throws {
    let url = tempDB()
    let store = try SnippetStore(url: url)
    try store.importSnippets((0..<10_000).map { snip(String(format: ";k%05d", $0), "Body number \($0) with some ordinary text.") })
    let clock = ContinuousClock()
    var entries: [ShortcutIndex.Entry] = []
    let t = clock.measure { entries = (try? SnippetStore(url: url).indexEntries()) ?? [] }
    #expect(entries.count == 10_000)
    #expect(t < .seconds(2)) // generous debug bound; real numbers in docs/development/benchmarks.md
}

@Test func dryRunImportChecksEverythingAndChangesNothing() throws {
    let store = try SnippetStore(url: tempDB())
    try store.insert(snip("/exists"))
    #expect(throws: StoreError.self) { try store.importSnippets([snip("/exists")], dryRun: true) }
    try store.importSnippets([snip("/new")], dryRun: true)
    #expect(try store.counts().live == 1)
}

@Test func fileStampChangesOnEveryWriteAndNotOtherwise() throws {
    let url = tempDB()
    let store = try SnippetStore(url: url)
    let s0 = try #require(SnippetStore.fileStamp(url))
    #expect(SnippetStore.fileStamp(url) == s0)           // unchanged file: the agent skips the read
    _ = try store.all()
    #expect(SnippetStore.fileStamp(url) == s0)           // reads don't change it
    let a = snip("/a"); try store.insert(a)
    let s1 = try #require(SnippetStore.fileStamp(url))
    #expect(s1 != s0)
    var edited = a; edited.content = "bod2"              // in-place page rewrite, file size unchanged
    _ = try store.update(edited)
    #expect(SnippetStore.fileStamp(url) != s1)
    #expect(SnippetStore.fileStamp(url.deletingLastPathComponent().appendingPathComponent("missing.sqlite3")) == nil)
}

@Test func foldersAreEntitiesThatCanBeEmptyRenamedAndDeleted() throws {
    let store = try SnippetStore(url: tempDB())
    let work = try store.createFolder("  Work ")
    let empty = try store.createFolder("Empty")
    #expect(throws: StoreError.self) { try store.createFolder("work") }        // case-insensitive uniqueness
    #expect(throws: StoreError.self) { try store.createFolder("   ") }
    var a = snip("/a"); a.folderID = work.id
    var b = snip("/b"); b.folder = "WORK"                                       // by name: resolves to the same folder
    try store.insert(a); try store.insert(b)
    #expect(try store.find("/b")?.folderID == work.id && store.find("/b")?.folder == "Work")
    #expect(try store.folders().map(\.name) == ["Empty", "Work"])             // empty folders exist

    try store.renameFolder(id: work.id, to: "Office")                          // one row; snippets untouched
    #expect(try store.find("/a")?.folder == "Office" && store.find("/a")?.revision == 1)
    #expect(throws: StoreError.self) { try store.renameFolder(id: empty.id, to: "office") }

    try store.moveSnippets([store.find("/a")!.id], toFolder: empty.id)
    #expect(try store.find("/a")?.folderID == empty.id && store.find("/a")?.revision == 2)
    try store.deleteFolder(id: empty.id)                                       // snippets kept, unfiled
    #expect(try store.find("/a")?.folderID == nil && store.find("/a")?.content == "body")
    #expect(try store.folders().map(\.name) == ["Office"])
    var stale = try store.find("/b")!; stale.folderID = empty.id                // writing into a deleted folder fails
    #expect(throws: StoreError.self) { try store.update(stale) }
}

@Test func migrationFromV1KeepsSnippetsAndTurnsFolderNamesIntoFolders() throws {
    let url = tempDB()
    try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
    var db: OpaquePointer?
    #expect(sqlite3_open(url.path, &db) == SQLITE_OK)
    let v1 = """
        CREATE TABLE snippets (id TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL, shortcut TEXT NOT NULL, content TEXT NOT NULL,
          description TEXT, folder TEXT, trigger TEXT NOT NULL DEFAULT 'immediate' CHECK (trigger IN ('immediate','delimiter')),
          enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0,1)), created_at INTEGER NOT NULL, modified_at INTEGER NOT NULL,
          revision INTEGER NOT NULL DEFAULT 1, device_id TEXT NOT NULL, deleted INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0,1))) STRICT;
        CREATE UNIQUE INDEX snippets_live_shortcut ON snippets(shortcut) WHERE deleted = 0;
        CREATE INDEX snippets_live_folder ON snippets(folder) WHERE deleted = 0;
        CREATE TABLE meta (key TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL) STRICT;
        INSERT INTO meta VALUES ('device_id', 'dev');
        INSERT INTO snippets (id, name, shortcut, content, folder, created_at, modified_at, device_id) VALUES
          ('11111111-1111-1111-1111-111111111111', 'A', '/a', 'alpha', 'Work', 1, 1, 'dev'),
          ('22222222-2222-2222-2222-222222222222', 'B', '/b', 'beta {x}', ' work ', 1, 1, 'dev'),
          ('33333333-3333-3333-3333-333333333333', 'C', '/c', 'gamma', NULL, 1, 1, 'dev');
        PRAGMA user_version = 1;
        """
    #expect(sqlite3_exec(db, v1, nil, nil, nil) == SQLITE_OK)
    sqlite3_close(db)

    let store = try SnippetStore(url: url)
    #expect(try store.currentSchemaVersion() == SnippetStore.schemaVersion)
    let folders = try store.folders()
    #expect(folders.count == 1)                                                // "Work" and " work " merged
    let all = try store.all()
    #expect(all.map(\.content) == ["alpha", "beta {x}", "gamma"])             // data untouched, plain text stays plain
    #expect(all[0].folderID == folders[0].id && all[1].folderID == folders[0].id && all[2].folderID == nil)
    #expect(all.allSatisfy { !$0.isTemplate && $0.revision == 1 })
}

@Test func templatesAreValidatedWhenSaved() throws {
    let store = try SnippetStore(url: tempDB())
    var t = snip("/t", "Hi {var:name|there}"); t.isTemplate = true
    try store.insert(t)
    #expect(try store.indexEntries().first?.isTemplate == true)
    var bad = snip("/bad", "Hi {nope}"); bad.isTemplate = true
    #expect(throws: StoreError.self) { try store.insert(bad) }
    var plain = snip("/p", "Hi {nope}")                                        // plain text: braces are just text
    try store.insert(plain)
    plain = try store.find("/p")!; plain.isTemplate = true
    #expect(throws: StoreError.self) { try store.update(plain) }
    #expect(try store.snippetBodies(["/t", "/p", "/missing"]).keys.sorted() == ["/p", "/t"])
}

@Test func counterReservationsCommitOrRollBack() throws {
    let url = tempDB()
    let store = try SnippetStore(url: url)
    try store.beginTransaction()
    #expect(try store.reserveCounter("invoice") == 1)
    #expect(try store.reserveCounter("invoice") == 2)
    store.rollback()                                                           // failed expansion: nothing consumed
    #expect(try store.counterValue("invoice") == 0)
    try store.beginTransaction()
    #expect(try store.reserveCounter("invoice") == 1)
    try store.commit()
    #expect(try SnippetStore(url: url).counterValue("invoice") == 1)           // persists across connections/restarts
    try store.setCounter("invoice", to: 41)
    try store.beginTransaction(); #expect(try store.reserveCounter("invoice") == 42); try store.commit()
    try store.setCounter("invoice", to: nil)
    #expect(try store.counters().isEmpty)
}

@Test func concurrentCounterReservationsNeverRepeat() async throws {
    let url = tempDB()
    _ = try SnippetStore(url: url)
    let values = try await withThrowingTaskGroup(of: [Int].self) { group in
        for _ in 0..<4 {
            group.addTask {
                let store = try SnippetStore(url: url, checkIntegrity: false)
                var got: [Int] = []
                for _ in 0..<25 {
                    try store.beginTransaction()
                    got.append(try store.reserveCounter("n"))
                    try store.commit()
                }
                return got
            }
        }
        return try await group.reduce(into: [Int]()) { $0 += $1 }
    }
    #expect(values.sorted() == Array(1...100))
}

@Test func variablesAreStoredAndValidated() throws {
    let store = try SnippetStore(url: tempDB())
    try store.setVariable("first_name", to: "Anu")
    #expect(try store.variables() == ["first_name": "Anu"])
    #expect(throws: StoreError.self) { try store.setVariable("1bad", to: "x") }
    try store.setVariable("first_name", to: nil)
    #expect(try store.variables().isEmpty)
}

@Test func archiveImportRecreatesFoldersIncludingEmptyOnes() throws {
    let store = try SnippetStore(url: tempDB())
    var s = snip("/x"); s.folder = "Clients"; s.folderID = UUID()               // a foreign id from another database is ignored
    try store.importSnippets([s], folders: ["Clients", "Empty"])
    #expect(try store.folders().map(\.name) == ["Clients", "Empty"])
    #expect(try store.find("/x")?.folder == "Clients")
}
