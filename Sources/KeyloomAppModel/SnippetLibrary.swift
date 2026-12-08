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
}

/// The main window's view of the database. Created when the window opens and released when it closes, together with
/// its loaded snippets and SQLite connection. Validation, conflicts, filtering and folder rules live in
/// KeyloomCore/KeyloomStorage; this class only orchestrates them and notifies the agent after each write.
@MainActor @Observable
public final class SnippetLibrary {
    public private(set) var snippets: [Snippet] = []
    public private(set) var folders: [Folder] = []
    public private(set) var variables: [String: String] = [:]
    public private(set) var loadError: String?
    public var sidebar: SidebarItem = .all
    public var query = ""

    @ObservationIgnored public let storeURL: URL
    @ObservationIgnored private let notifies: Bool
    @ObservationIgnored private var store: SnippetStore?
    @ObservationIgnored private var changeToken: Int32 = 0
    @ObservationIgnored private var listening = false
    @ObservationIgnored private var lastStamp: SnippetStore.FileStamp?
    @ObservationIgnored private var openedStamp: SnippetStore.FileStamp?

    /// `notifies: false` in tests: no Darwin notifications are posted or observed.
    public init(storeURL: URL = SnippetStore.defaultURL(), notifies: Bool = true) {
        self.storeURL = storeURL
        self.notifies = notifies
    }

    public var visible: [Snippet] { snippets.filter { sidebar.includes($0) && SnippetFilter.matches($0, query: query) } }
    public func count(in folder: Folder) -> Int { snippets.lazy.filter { $0.folderID == folder.id }.count }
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
        if listening { notify_cancel(changeToken); listening = false }
        store?.close()
        store = nil
        openedStamp = nil
        snippets = []
        folders = []
        variables = [:]
    }

    /// The connection, reopened when the file at `storeURL` is no longer the one it was opened on (restore, repair,
    /// Delete All), so nothing reads or writes a replaced file. Refused while a restore or deletion is running.
    func withStore<T>(_ body: (SnippetStore) throws -> T) throws -> T {
        if DataOperationLock.isBusy(storeURL) { throw ValidationError("Keyloom is replacing or deleting its data. Try again in a moment.") }
        if let open = store, !(SnippetStore.fileStamp(storeURL)?.isSameFile(as: openedStamp) ?? false) {
            open.close()
            store = nil
        }
        if store == nil {
            store = try SnippetStore(url: storeURL)
            openedStamp = SnippetStore.fileStamp(storeURL)
        }
        return try body(store!)
    }

    public func reload() {
        guard !DataOperationLock.isBusy(storeURL) else { return } // the end of the operation posts a change; reload then
        do {
            lastStamp = SnippetStore.fileStamp(storeURL)
            try withStore { store in
                snippets = try store.all()
                folders = try store.folders()
                variables = try store.variables()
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
        ((try? withStore { try $0.counterValue(name) }) ?? 0) + 1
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
}
