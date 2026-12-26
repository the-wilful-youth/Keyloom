import Foundation
import KeyloomCore
import KeyloomStorage
import Testing
@testable import KeyloomSync

/// Two real SnippetStores (temp directories) syncing through a temp FolderTransport.
private struct RealDevice {
    let store: SnippetStore
    let engine: SyncEngine

    init(_ name: String, folder: URL, code: String) throws {
        store = try SnippetStore(url: makeTempFolder().appendingPathComponent("\(name).sqlite"))
        engine = SyncEngine(store: store, transport: FolderTransport(url: folder),
                            keys: InMemoryKeyStore(try SyncKeyring(recoveryCode: code)), deviceName: name)
    }

    func snippet(_ shortcut: String) throws -> Snippet? { try store.all().first { $0.shortcut == shortcut } }

    func setContent(_ shortcut: String, _ content: String) throws {
        var s = try #require(try snippet(shortcut))
        s.content = content
        try store.update(s)
    }

    @discardableResult
    func sync() throws -> SyncRunResult {
        let r = try engine.syncOnce()
        #expect(r.issues.isEmpty, "\(r.issues)")
        return r
    }
}

private func pairReal() throws -> (RealDevice, RealDevice) {
    let folder = makeTempFolder()
    let code = SyncKeyring.generate().recoveryCode
    return (try RealDevice("Mac A", folder: folder, code: code), try RealDevice("Mac B", folder: folder, code: code))
}

@Test func snippetStoresSyncCreateEditDelete() throws {
    let (a, b) = try pairReal()
    try a.store.insert(Snippet(name: "Hello", shortcut: ";hi", content: "Hello there", folder: "Greetings"))
    try a.sync(); try b.sync()
    let received = try #require(try b.snippet(";hi"))
    #expect(received.content == "Hello there" && received.folder == "Greetings")
    #expect(try b.engine.store.peers().first?.name == "Mac A")

    try b.setContent(";hi", "Hi!")
    try b.sync(); try a.sync()
    #expect(try a.snippet(";hi")?.content == "Hi!")

    try a.store.delete(id: received.id)
    try a.sync(); try b.sync()
    #expect(try b.snippet(";hi") == nil)
    #expect(try a.store.conflicts().isEmpty && (try b.store.conflicts()).isEmpty)
    #expect(try a.sync().pushedBundles == 0 && (try b.sync()).applied == 0) // idempotent
}

@Test func snippetStoresPreserveConcurrentEdits() throws {
    let (a, b) = try pairReal()
    try a.store.insert(Snippet(name: "Sig", shortcut: ";sig", content: "base"))
    try a.sync(); try b.sync()

    // Same number of edits on both sides.
    try a.setContent(";sig", "from A")
    try b.setContent(";sig", "from B")
    try a.sync()
    #expect(try b.sync().conflicts.count == 1)
    #expect(try a.sync().conflicts.count == 1)
    #expect(try a.snippet(";sig")?.content == "from A" && (try b.snippet(";sig"))?.content == "from B")
}

@Test func snippetStoresMoreEditsElsewhereDoNotLoseData() throws {
    let (a, b) = try pairReal()
    try a.store.insert(Snippet(name: "Sig", shortcut: ";sig", content: "base"))
    try a.sync(); try b.sync()
    try a.setContent(";sig", "A once")
    for i in 1...3 { try b.setContent(";sig", "B edit \(i)") }
    try a.sync()
    #expect(try b.sync().conflicts.count == 1) // B keeps its own and stores A's edit: nothing silently lost
    #expect(try b.snippet(";sig")?.content == "B edit 3")
    #expect(try a.sync().conflicts.count == 1) // A keeps its own and stores B's
    #expect(try a.snippet(";sig")?.content == "A once")
    #expect(try a.store.conflicts().first?.remote.revision == 4)
}
