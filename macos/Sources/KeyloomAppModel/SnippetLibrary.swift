import Foundation
import KeyloomCore
import KeyloomStorage
import KeyloomTemplates
import notify

public enum SidebarItem: Hashable, Sendable {
    case all, enabled, disabled, unfiled, templates
    case folder(UUID)

    public func includes(_ s: Snippet) -> Bool {
        switch self {
        case .all: return true
        case .enabled: return s.enabled
        case .disabled: return !s.enabled
        case .unfiled: return s.folderID == nil
        case .templates: return s.isTemplate
        case .folder(let id): return s.folderID == id
        }
    }

    /// Snippet count for every sidebar item, in one pass. Computed once per library reload, never per render.
    public static func counts(_ snippets: [Snippet]) -> [SidebarItem: Int] {
        var counts: [SidebarItem: Int] = [.all: snippets.count]
        for s in snippets {
            counts[s.enabled ? .enabled : .disabled, default: 0] += 1
            if s.isTemplate { counts[.templates, default: 0] += 1 }
            counts[s.folderID.map(SidebarItem.folder) ?? .unfiled, default: 0] += 1
        }
        return counts
    }
}

/// The list's order. Name and date ties keep the store order; Shortcut A–Z is the store's own order (SQLite BINARY,
/// i.e. code-point order), so the default changes nothing.
public enum SnippetSort: String, CaseIterable, Sendable {
    case nameAscending, nameDescending, shortcutAscending, shortcutDescending, recentlyModified, recentlyCreated

    public var title: String {
        switch self {
        case .nameAscending: return "Name A–Z"
        case .nameDescending: return "Name Z–A"
        case .shortcutAscending: return "Shortcut A–Z"
        case .shortcutDescending: return "Shortcut Z–A"
        case .recentlyModified: return "Recently Modified"
        case .recentlyCreated: return "Recently Created"
        }
    }

    /// Stable: equal keys keep their input order (index tie-break; `sorted(by:)` doesn't promise stability).
    public func sorted(_ snippets: [Snippet]) -> [Snippet] {
        let inOrder: (Snippet, Snippet) -> ComparisonResult = switch self {
        case .nameAscending: { $0.name.localizedStandardCompare($1.name) }
        case .nameDescending: { $1.name.localizedStandardCompare($0.name) }
        case .shortcutAscending: { $0.shortcut == $1.shortcut ? .orderedSame : $0.shortcut < $1.shortcut ? .orderedAscending : .orderedDescending }
        case .shortcutDescending: { $0.shortcut == $1.shortcut ? .orderedSame : $0.shortcut > $1.shortcut ? .orderedAscending : .orderedDescending }
        case .recentlyModified: { $0.modifiedAt == $1.modifiedAt ? .orderedSame : $0.modifiedAt > $1.modifiedAt ? .orderedAscending : .orderedDescending }
        case .recentlyCreated: { $0.createdAt == $1.createdAt ? .orderedSame : $0.createdAt > $1.createdAt ? .orderedAscending : .orderedDescending }
        }
        return snippets.enumerated().sorted { a, b in
            switch inOrder(a.element, b.element) {
            case .orderedAscending: return true
            case .orderedDescending: return false
            case .orderedSame: return a.offset < b.offset
            }
        }.map(\.element)
    }
}

/// The main window's view of the database. Created when the window opens and released when it closes, together with
/// its loaded snippets and SQLite connection. Validation, conflicts, filtering and folder rules live in
/// KeyloomCore/KeyloomStorage; this class only orchestrates them and notifies the agent after each write.
@MainActor @Observable
public final class SnippetLibrary {
    public private(set) var snippets: [Snippet] = []
    public private(set) var folders: [Folder] = []
    public private(set) var variables: [String: String] = [:]
    /// Counter values as of the last reload (the agent's increments post a change, which reloads), for previews.
    private var counters: [String: Int] = [:]
    public private(set) var loadError: String?
    /// Sidebar badge counts, refreshed with `snippets` (SidebarItem.counts).
    public private(set) var counts: [SidebarItem: Int] = [:]
    public var sidebar: SidebarItem = .all
    public var query = ""
    public var sort: SnippetSort = .shortcutAscending

    @ObservationIgnored public let storeURL: URL
    @ObservationIgnored private let notifies: Bool
    @ObservationIgnored private var store: SnippetStore?
    @ObservationIgnored private var changeToken: Int32 = 0
    @ObservationIgnored private var listening = false
    @ObservationIgnored private var lastStamp: SnippetStore.FileStamp?
    @ObservationIgnored private var openedStamp: SnippetStore.FileStamp?
    /// Bumped whenever `snippets` may have changed (reload, close); keys the derived caches below.
    @ObservationIgnored public private(set) var revision = 0
    @ObservationIgnored private var visibleCache: (revision: Int, sidebar: SidebarItem, query: String, sort: SnippetSort, result: [Snippet])?
    @ObservationIgnored private var tableCache: (revision: Int, table: SnippetRules.ShortcutTable)?

    /// `notifies: false` in tests: no Darwin notifications are posted or observed.
    public init(storeURL: URL = SnippetStore.defaultURL(), notifies: Bool = true) {
        self.storeURL = storeURL
        self.notifies = notifies
    }

    /// The list's snippets, memoised per (revision, sidebar, query, sort): an editor keystroke re-renders without re-filtering.
    /// All four observed properties are read first, so Observation tracking is the same as without the cache.
    public var visible: [Snippet] {
        let snippets = self.snippets, sidebar = self.sidebar, query = self.query, sort = self.sort
        if let c = visibleCache, c.revision == revision, c.sidebar == sidebar, c.query == query, c.sort == sort { return c.result }
        let terms = query.split(whereSeparator: \.isWhitespace)
        let result = sort.sorted(snippets.filter { sidebar.includes($0) && SnippetFilter.matches($0, terms: terms) })
        visibleCache = (revision, sidebar, query, sort, result)
        return result
    }

    /// Shortcut counts for conflict checks and reference lookups, built once per revision (reads `snippets`, so it is tracked).
    public var shortcutTable: SnippetRules.ShortcutTable {
        let snippets = self.snippets
        if let c = tableCache, c.revision == revision { return c.table }
        let table = SnippetRules.ShortcutTable(snippets)
        tableCache = (revision, table)
        return table
    }

    public func count(_ item: SidebarItem) -> Int { counts[item] ?? 0 }
    public func snippet(_ id: UUID?) -> Snippet? { id.flatMap { id in snippets.first { $0.id == id } } }
    public func folder(_ id: UUID?) -> Folder? { id.flatMap { id in folders.first { $0.id == id } } }

    /// Window opened: load, and follow changes made elsewhere (CLI, import, agent counters) through the notification.
    public func open() {
        if notifies, !listening {
            notify_register_dispatch(ChangeNotification.snippetsChanged, &changeToken, .main) { [weak self] _ in
                MainActor.assumeIsolated { self?.reloadIfChanged() }
            }
            listening = true
        }
        reload()
    }

    /// Window closed: drop the connection, the notification registration and the loaded data.
    public func close() {
        revision &+= 1
        if listening { notify_cancel(changeToken); listening = false }
        store?.close()
        store = nil
        openedStamp = nil
        snippets = []
        counts = [:]
        folders = []
        variables = [:]
        counters = [:]
    }

    /// The connection, reopened when the file at `storeURL` is no longer the one it was opened on (restore, repair,
    /// Delete All), so nothing reads or writes a replaced file. Refused while a restore or deletion is running.
    func withStore<T>(_ body: (SnippetStore) throws -> T) throws -> T {
        if DataOperationLock.isBusy(storeURL) { throw ValidationError("Keyloom is replacing or deleting its data. Try again in a moment.") }
        let access = try DataOperationLock.crossProcessAccess(storeURL)
        defer { withExtendedLifetime(access) {} }
        if let open = store, !(SnippetStore.fileStamp(storeURL)?.isSameFile(as: openedStamp) ?? false) {
            open.close()
            store = nil
        }
        if store == nil {
            store = try SnippetStore(url: storeURL, coordinated: false) // revalidated under `access` on every use
            openedStamp = SnippetStore.fileStamp(storeURL)
        }
        return try body(store!)
    }

    public func reload() {
        guard !DataOperationLock.isBusy(storeURL) else { return } // the end of the operation posts a change; reload then
        defer { revision &+= 1 }
        do {
            lastStamp = SnippetStore.fileStamp(storeURL)
            try withStore { store in
                snippets = try store.all()
                counts = SidebarItem.counts(snippets)
                folders = try store.folders()
                variables = try store.variables()
                counters = Dictionary(((try? store.counters()) ?? []).map { ($0.name, $0.value) }, uniquingKeysWith: { a, _ in a })
            }
            if case .folder(let id) = sidebar, folder(id) == nil { sidebar = .all }
            loadError = nil
        } catch {
            loadError = UserMessage.text(for: error)
        }
    }

    /// Our own writes post the notification too; the file stamp makes those (and spoofed posts) a no-op.
    private func reloadIfChanged() {
        if SnippetStore.fileStamp(storeURL) != lastStamp { reload() }
    }

    // MARK: writes (each followed by a change notification so the agent reloads)

    @discardableResult
    public func save(_ snippet: Snippet, isNew: Bool) throws -> Snippet {
        let saved = try withStore { store -> Snippet in
            if isNew { try store.insert(snippet); return try store.find(snippet.id.uuidString) ?? snippet }
            return try store.update(snippet)
        }
        didWrite()
        return saved
    }

    public func delete(_ id: UUID) throws {
        try withStore { try $0.delete(id: id) }
        didWrite()
    }

    public func setEnabled(_ id: UUID, _ enabled: Bool) throws {
        guard var s = snippet(id), s.enabled != enabled else { return }
        s.enabled = enabled
        try withStore { _ = try $0.update(s) }
        didWrite()
    }

    @discardableResult
    public func createFolder(_ name: String) throws -> Folder {
        let folder = try withStore { try $0.createFolder(name) }
        didWrite()
        return folder
    }

    public func renameFolder(_ id: UUID, to name: String) throws {
        try withStore { try $0.renameFolder(id: id, to: name) }
        didWrite()
    }

    /// Deletes the folder; its snippets are kept and become unfiled.
    public func deleteFolder(_ id: UUID) throws {
        try withStore { try $0.deleteFolder(id: id) }
        if sidebar == .folder(id) { sidebar = .unfiled }
        didWrite()
    }

    public func move(_ ids: [UUID], to folderID: UUID?) throws {
        try withStore { try $0.moveSnippets(ids, toFolder: folderID) }
        didWrite()
    }

    /// Adds a gallery example (TemplateExamples) as a new, disabled template: it never expands until the user enables it.
    @discardableResult
    public func addExample(_ example: TemplateExample, shortcut: String, folderID: UUID? = nil) throws -> Snippet {
        try save(Snippet(name: example.title, shortcut: shortcut.trimmingCharacters(in: .whitespaces), content: example.source,
                         folderID: folderID, isTemplate: true, trigger: .immediate, enabled: false), isNew: true)
    }

    /// Would-be next value of a counter (never writes); for previews.
    public func peekCounter(_ name: String) -> Int {
        (counters[name] ?? 0) + 1
    }

    private func didWrite() {
        if notifies { ChangeNotification.post() }
        reload()
    }
}

/// Store locations a restore or Delete All is replacing or removing right now. Libraries neither read nor reopen them
/// meanwhile (a reopen would recreate the database mid-deletion). Keyed by path, so unrelated stores are unaffected.
@MainActor
enum DataOperationLock {
    private static var paths: Set<String> = []

    static func isBusy(_ url: URL) -> Bool {
        let path = url.standardizedFileURL.path
        return paths.contains { path == $0 || path.hasPrefix($0 + "/") }
    }

    static func acquire(_ url: URL) -> Bool {
        guard !isBusy(url) else { return false }
        paths.insert(url.standardizedFileURL.path)
        return true
    }

    static func release(_ url: URL) { paths.remove(url.standardizedFileURL.path) }

    /// Shared access across processes: refused while another cooperating process (the CLI's restore or repair, or
    /// another Keyloom) maintains this database. Hold the result for the duration of the access.
    nonisolated static func crossProcessAccess(_ storeURL: URL) throws -> DatabaseMaintenanceLock {
        guard let lock = try DatabaseMaintenanceLock.tryAcquire(forDatabase: storeURL, .shared) else {
            throw ValidationError(DatabaseMaintenanceLock.busyMessage)
        }
        return lock
    }
}
