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
    #expect(throws: StoreError.newerSchema(found: 99, supported: 1)) { try SnippetStore(url: url) }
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
    #expect(t < .seconds(2)) // generous debug bound; real numbers in docs/BENCHMARKS.md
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

@Test func renamingAndRemovingAFolderMovesOnlyItsSnippets() throws {
    let store = try SnippetStore(url: tempDB())
    var a = snip("/a"); a.folder = "Work"
    var b = snip("/b"); b.folder = "Work"
    var c = snip("/c"); c.folder = "Home"
    for s in [a, b, c] { try store.insert(s) }
    #expect(try store.renameFolder("Work", to: "  Office ") == 2)
    #expect(try store.all(folder: "Office").map(\.shortcut) == ["/a", "/b"])
    #expect(try store.find("/a")?.revision == 2)                      // counts as an edit (sync, optimistic concurrency)
    #expect(try store.renameFolder("Office", to: "") == 2)            // "delete folder": snippets kept, unfiled
    #expect(try store.find("/a")?.folder == nil && store.find("/c")?.folder == "Home")
    #expect(throws: StoreError.self) { try store.renameFolder("Home", to: String(repeating: "x", count: 201)) }
}
