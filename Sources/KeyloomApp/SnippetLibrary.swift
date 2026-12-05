import Foundation
import KeyloomCore
import KeyloomStorage
import notify

enum SidebarItem: Hashable {
    case all, enabled, disabled, unfiled
    case folder(String)

    func includes(_ s: Snippet) -> Bool {
        switch self {
        case .all: return true
        case .enabled: return s.enabled
        case .disabled: return !s.enabled
        case .unfiled: return (s.folder ?? "").isEmpty
        case .folder(let f): return s.folder == f
        }
    }
}

/// The main window's view of the database. Created when the window opens and released when it closes, together with
/// its loaded snippets and SQLite connection. Validation, conflicts, filtering and folder changes are delegated to
/// KeyloomCore/KeyloomStorage; this class only orchestrates them and notifies the agent after each write.
@MainActor @Observable
final class SnippetLibrary {
    private(set) var snippets: [Snippet] = []
    private(set) var loadError: String?
    var sidebar: SidebarItem = .all
    var query = ""

    @ObservationIgnored private var store: SnippetStore?
    @ObservationIgnored private var changeToken: Int32 = 0
    @ObservationIgnored private var listening = false
    @ObservationIgnored private var lastStamp: SnippetStore.FileStamp?

    var visible: [Snippet] { snippets.filter { sidebar.includes($0) && SnippetFilter.matches($0, query: query) } }
    var folders: [(name: String, count: Int)] { SnippetFilter.folders(in: snippets) }
    func snippet(_ id: UUID?) -> Snippet? { id.flatMap { id in snippets.first { $0.id == id } } }

    /// Window opened: load, and follow changes made elsewhere (CLI, import) through the same notification the agent uses.
    func open() {
        if !listening {
            notify_register_dispatch(ChangeNotification.snippetsChanged, &changeToken, .main) { [weak self] _ in
                MainActor.assumeIsolated { self?.reloadIfChanged() }
            }
            listening = true
        }
        reload()
    }

    /// Window closed: drop the connection, the notification registration and the loaded data.
    func close() {
        if listening { notify_cancel(changeToken); listening = false }
        store?.close()
        store = nil
        snippets = []
    }

    private func withStore<T>(_ body: (SnippetStore) throws -> T) throws -> T {
        if store == nil { store = try SnippetStore() }
        return try body(store!)
    }

    func reload() {
        do {
            lastStamp = SnippetStore.fileStamp()
            snippets = try withStore { try $0.all() }
            loadError = nil
        } catch {
            loadError = String(describing: error)
        }
    }

    /// Our own writes post the notification too; the file stamp makes those (and spoofed posts) a no-op.
    private func reloadIfChanged() {
        if SnippetStore.fileStamp() != lastStamp { reload() }
    }

    // MARK: writes (each followed by a change notification so the agent reloads)

    @discardableResult
    func save(_ snippet: Snippet, isNew: Bool) throws -> Snippet {
        let saved = try withStore { store -> Snippet in
            if isNew { try store.insert(snippet); return snippet }
            return try store.update(snippet)
        }
        didWrite()
        return saved
    }

    func delete(_ id: UUID) throws {
        try withStore { try $0.delete(id: id) }
        didWrite()
    }

    func setEnabled(_ id: UUID, _ enabled: Bool) throws {
        guard var s = snippet(id), s.enabled != enabled else { return }
        s.enabled = enabled
        try withStore { _ = try $0.update(s) }
        didWrite()
    }

    func renameFolder(_ folder: String, to newName: String?) throws {
        try withStore { _ = try $0.renameFolder(folder, to: newName) }
        if case .folder(folder) = sidebar { sidebar = newName.map { .folder($0) } ?? .unfiled }
        didWrite()
    }

    private func didWrite() {
        ChangeNotification.post()
        reload()
    }
}
