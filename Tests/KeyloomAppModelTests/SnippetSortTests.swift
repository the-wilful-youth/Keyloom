import Foundation
import Testing
@testable import KeyloomAppModel
import KeyloomCore
import KeyloomStorage

@MainActor @Suite struct SnippetSortTests {
    static let t0 = Date(timeIntervalSince1970: 1_000_000)
    static let seed = [
        Snippet(name: "item 10", shortcut: ";b", content: "x", createdAt: t0, modifiedAt: t0.addingTimeInterval(50)),
        Snippet(name: "Item 2", shortcut: "/a", content: "x", createdAt: t0.addingTimeInterval(30), modifiedAt: t0.addingTimeInterval(30)),
        Snippet(name: "Élan", shortcut: ";a", content: "x", createdAt: t0.addingTimeInterval(10), modifiedAt: t0.addingTimeInterval(90)),
        Snippet(name: "alpha", shortcut: ";c", content: "x", createdAt: t0.addingTimeInterval(30), modifiedAt: t0.addingTimeInterval(10)),
    ]

    // An optional, not `= seed`: a default argument is evaluated outside the suite's main-actor isolation (Swift 6).
    func names(_ sort: SnippetSort, _ s: [Snippet]? = nil) -> [String] { sort.sorted(s ?? Self.seed).map(\.name) }

    @Test func eachOrder() {
        #expect(names(.nameAscending) == ["alpha", "Élan", "Item 2", "item 10"]) // case/diacritic-insensitive, numeric
        #expect(names(.nameDescending) == ["item 10", "Item 2", "Élan", "alpha"])
        #expect(SnippetSort.shortcutAscending.sorted(Self.seed).map(\.shortcut) == ["/a", ";a", ";b", ";c"]) // SQLite BINARY order
        #expect(SnippetSort.shortcutDescending.sorted(Self.seed).map(\.shortcut) == [";c", ";b", ";a", "/a"])
        #expect(names(.recentlyModified) == ["Élan", "item 10", "Item 2", "alpha"])
        #expect(names(.recentlyCreated) == ["Item 2", "alpha", "Élan", "item 10"]) // equal dates keep input order
    }

    @Test func stableOnEqualKeys() {
        let same = (0..<20).map { Snippet(name: "Same", shortcut: ";s\($0)", content: "x", createdAt: Self.t0) }
        for sort in SnippetSort.allCases where sort != .shortcutAscending && sort != .shortcutDescending {
            #expect(sort.sorted(same).map(\.id) == same.map(\.id))
        }
    }

    @Test func libraryDefaultIsStoreOrderAndSortKeysTheMemo() throws {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("keyloom-sort-\(UUID().uuidString)/keyloom.sqlite3")
        let store = try SnippetStore(url: url)
        for s in Self.seed { try store.insert(s) }
        store.close()
        let lib = SnippetLibrary(storeURL: url, notifies: false)
        lib.open()
        defer { lib.close() }
        #expect(lib.sort == .shortcutAscending)
        #expect(lib.visible == lib.snippets) // the store's ORDER BY shortcut: the default changes nothing
        lib.sort = .nameAscending
        #expect(lib.visible.map(\.name) == ["alpha", "Élan", "Item 2", "item 10"]) // cache invalidated by the sort
        lib.sort = .shortcutAscending
        #expect(lib.visible == lib.snippets)
    }
}
