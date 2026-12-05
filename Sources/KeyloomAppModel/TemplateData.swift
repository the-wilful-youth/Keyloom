import Foundation
import KeyloomCore
import KeyloomStorage
import KeyloomTemplates

/// Variables and counters for Settings → Templates. Opens the store per operation (the settings window may be open
/// without the main window) and notifies the agent so its next expansion sees the change.
@MainActor @Observable
public final class TemplateData {
    public private(set) var variables: [(name: String, value: String)] = []
    public private(set) var counters: [(name: String, value: Int)] = []
    public var error: String?
    @ObservationIgnored private let storeURL: URL
    @ObservationIgnored private let notifies: Bool

    public init(storeURL: URL = SnippetStore.defaultURL(), notifies: Bool = true) {
        self.storeURL = storeURL
        self.notifies = notifies
    }

    public func load() {
        perform(notify: false) { _ in }
    }

    public func setVariable(_ name: String, _ value: String?) {
        perform { try $0.setVariable(name.trimmingCharacters(in: .whitespaces), to: value) }
    }

    /// `value` is the last used number; the next expansion inserts value + 1. nil forgets the counter.
    public func setCounter(_ name: String, _ value: Int?) {
        perform { try $0.setCounter(name, to: value) }
    }

    public static func isValidName(_ name: String) -> Bool { TemplateNames.isValid(name) }

    private func perform(notify: Bool = true, _ body: (SnippetStore) throws -> Void) {
        do {
            let store = try SnippetStore(url: storeURL)
            defer { store.close() }
            try body(store)
            variables = try store.variables().sorted { $0.key < $1.key }.map { (name: $0.key, value: $0.value) }
            counters = try store.counters()
            error = nil
            if notify && notifies { ChangeNotification.post() }
        } catch {
            self.error = String(describing: error)
        }
    }
}

/// JSON archive import/export logic (the app shows the panels and alerts). Same format, limits and all-or-nothing
/// import as `keyloom import/export`.
public enum ArchiveService {
    public struct Plan: Sendable {
        public let snippets: [Snippet]
        public let folders: [String]
    }

    /// Reads and fully validates an archive against the database (dry run); nothing is written.
    public static func prepareImport(from url: URL, storeURL: URL = SnippetStore.defaultURL()) throws -> Plan {
        let size = (try FileManager.default.attributesOfItem(atPath: url.path)[.size] as? Int64) ?? 0
        guard size <= SnippetArchive.maxBytes else { throw ValidationError("the file is larger than 50 MB") }
        let archive = try SnippetArchive.decode(Data(contentsOf: url))
        let store = try SnippetStore(url: storeURL)
        defer { store.close() }
        try store.importSnippets(archive.snippets, folders: archive.folders ?? [], dryRun: true)
        return Plan(snippets: archive.snippets, folders: archive.folders ?? [])
    }

    public static func commitImport(_ plan: Plan, storeURL: URL = SnippetStore.defaultURL(), notify: Bool = true) throws {
        let store = try SnippetStore(url: storeURL)
        defer { store.close() }
        try store.importSnippets(plan.snippets, folders: plan.folders)
        if notify { ChangeNotification.post() }
    }

    /// Writes every snippet and folder name, owner-only (0600). Returns the number of snippets.
    @discardableResult
    public static func export(to url: URL, storeURL: URL = SnippetStore.defaultURL()) throws -> Int {
        let store = try SnippetStore(url: storeURL)
        defer { store.close() }
        let snippets = try store.all()
        let data = try SnippetArchive(snippets: snippets, folders: try store.folders().map(\.name)).encode()
        guard FileManager.default.createFile(atPath: url.path, contents: data, attributes: [.posixPermissions: 0o600]) else {
            throw CocoaError(.fileWriteUnknown)
        }
        return snippets.count
    }
}


