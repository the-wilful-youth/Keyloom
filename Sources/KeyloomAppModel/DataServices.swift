import Foundation
import KeyloomCore
import KeyloomMigration
import KeyloomStorage
import KeyloomTemplates

public typealias ImportFormat = KeyloomMigration.ImportFormat

/// Import and export logic (the app shows the panels and alerts). Same adapters, limits and all-or-nothing import as
/// `keyloom import/export`.
public enum ArchiveService {
    public struct Plan: Sendable {
        public let format: ImportFormat
        public let archive: SnippetArchive
        public let warnings: [String]
        public let rejectedCount: Int
        /// Security review S-14: what imported templates can read or do, disclosed before importing.
        public let notes: [String]

        public var snippets: [Snippet] { archive.snippets }
        public var folders: [String] { archive.folders ?? [] }
        public var variableCount: Int { archive.variables?.count ?? 0 }
        public var counterCount: Int { archive.counters?.count ?? 0 }
    }

    /// Reads, converts and fully validates a file against the database (dry run); nothing is written.
    /// `format` nil detects it from the extension and content.
    public static func prepareImport(from url: URL, format: ImportFormat? = nil, storeURL: URL = SnippetStore.defaultURL()) throws -> Plan {
        let size = (try FileManager.default.attributesOfItem(atPath: url.path)[.size] as? Int64) ?? 0
        guard size <= SnippetArchive.maxBytes else { throw ValidationError("the file is larger than 50 MB") }
        let data = try Data(contentsOf: url)
        let format = try format ?? ImportFormat.detect(data, fileExtension: url.pathExtension)
        let converted = try Importer.plan(data, format: format)
        // Keyloom archives may also carry variables and counters (opt-in at commit).
        let extras = format == .keyloom ? try? SnippetArchive.decode(data) : nil
        let archive = SnippetArchive(snippets: converted.snippets, folders: converted.folders,
                                     variables: extras?.variables, counters: extras?.counters)
        let store = try SnippetStore(url: storeURL, mode: .scratchCopy)
        defer { store.close() }
        try store.importArchive(archive, includeVariables: true, includeCounters: true, dryRun: true)
        return Plan(format: format, archive: archive, warnings: converted.warnings.map(\.description),
                    rejectedCount: converted.rejectedCount, notes: notes(for: converted.snippets))
    }

    public static func notes(for snippets: [Snippet]) -> [String] {
        var clipboard: [String] = [], counters: [String] = [], nested: [String] = [], forms: [String] = []
        for s in snippets where s.isTemplate {
            guard let t = try? TemplateCompiler.compile(s.content) else { continue }
            if t.usesClipboard { clipboard.append(s.shortcut) }
            if t.usesCounters { counters.append(s.shortcut) }
            if !t.snippetReferences.isEmpty { nested.append(s.shortcut) }
            if t.isInteractive { forms.append(s.shortcut) }
        }
        func list(_ l: [String]) -> String { l.prefix(8).joined(separator: ", ") + (l.count > 8 ? " (+\(l.count - 8) more)" : "") }
        var notes: [String] = []
        if !clipboard.isEmpty { notes.append("\(clipboard.count) template(s) insert your clipboard when expanded: \(list(clipboard)). Whatever you copied last (even a password) would be typed.") }
        if !counters.isEmpty { notes.append("\(counters.count) template(s) use counters: \(list(counters)).") }
        if !nested.isEmpty { notes.append("\(nested.count) template(s) insert other snippets: \(list(nested)).") }
        if !forms.isEmpty { notes.append("\(forms.count) template(s) open a form: \(list(forms)).") }
        return notes
    }

    public static func commitImport(_ plan: Plan, includeVariables: Bool = false, includeCounters: Bool = false,
                                    storeURL: URL = SnippetStore.defaultURL(), notify: Bool = true) throws {
        let store = try SnippetStore(url: storeURL)
        defer { store.close() }
        try store.importArchive(plan.archive, includeVariables: includeVariables, includeCounters: includeCounters)
        if notify { ChangeNotification.post() }
    }

    public enum ExportScope: Hashable, Sendable {
        case all
        case folder(UUID)
        case snippets(Set<UUID>)
    }

    public enum ExportFormat: String, CaseIterable, Sendable { case json, csv }

    /// Writes owner-only (0600, atomic). Variables only when named (so sensitive ones only when explicitly ticked);
    /// counters opt-in. CSV carries snippets only. Returns the number of snippets.
    @discardableResult
    public static func export(to url: URL, scope: ExportScope = .all, format: ExportFormat = .json, variableNames: Set<String> = [],
                              includeCounters: Bool = false, storeURL: URL = SnippetStore.defaultURL()) throws -> Int {
        let store = try SnippetStore(url: storeURL, mode: .readOnly)
        defer { store.close() }
        let ids: Set<UUID>?
        switch scope {
        case .all: ids = nil
        case .folder(let id): ids = Set(try store.all().filter { $0.folderID == id }.map(\.id))
        case .snippets(let set): ids = set
        }
        let archive = try store.exportArchive(snippetIDs: ids, includeEmptyFolders: ids == nil, variableNames: variableNames,
                                              includeCounters: includeCounters)
        let data = format == .csv ? Data(DelimitedText.encode(archive.snippets).utf8) : try archive.encode()
        try OwnerOnlyFile.write(data, to: url)
        return archive.snippets.count
    }

    // MARK: backup and restore

    /// A consistent copy of the database (0600). Sensitive variables are left out unless asked for.
    public static func backup(to url: URL, includeSensitiveVariables: Bool = false, storeURL: URL = SnippetStore.defaultURL(),
                              replacingExisting: Bool = false) throws {
        let store = try SnippetStore(url: storeURL, mode: .readOnly)
        defer { store.close() }
        try store.backup(to: url, includeSensitiveVariables: includeSensitiveVariables, replacingExisting: replacingExisting)
    }

    /// Read-only check of a backup, for the confirmation.
    public static func inspectBackup(at url: URL) throws -> (snippets: Int, folders: Int, schema: Int) {
        try SnippetStore.validateBackup(at: url)
    }

    /// Replaces the database with the backup; the current one is kept next to it. Returns the kept file.
    @discardableResult
    public static func restore(from url: URL, storeURL: URL = SnippetStore.defaultURL(), notify: Bool = true) throws -> URL {
        let kept = try SnippetStore.restore(from: url, to: storeURL)
        if notify { ChangeNotification.post() }
        return kept
    }
}

/// Apps in which the agent never expands (Settings → Expansion).
@MainActor @Observable
public final class ExclusionsModel {
    public struct App: Hashable, Identifiable, Sendable {
        public var bundleID: String
        public var name: String
        public var id: String { bundleID }
        public init(bundleID: String, name: String) { self.bundleID = bundleID; self.name = name }
    }

    public private(set) var apps: [App] = []
    public var error: String?
    @ObservationIgnored private let storeURL: URL
    @ObservationIgnored private let notifies: Bool

    public init(storeURL: URL = SnippetStore.defaultURL(), notifies: Bool = true) {
        self.storeURL = storeURL
        self.notifies = notifies
    }

    /// Bundle id and display name of an .app chosen by the user; nil if it has no bundle identifier.
    public nonisolated static func app(at url: URL) -> App? {
        guard let bundle = Bundle(url: url), let id = bundle.bundleIdentifier, !id.isEmpty else { return nil }
        let name = bundle.object(forInfoDictionaryKey: "CFBundleDisplayName") as? String
            ?? bundle.object(forInfoDictionaryKey: "CFBundleName") as? String
            ?? url.deletingPathExtension().lastPathComponent
        return App(bundleID: id, name: name)
    }

    public func load() { perform(notify: false) { _ in } }
    public func add(_ app: App) { perform { try $0.setExcluded(bundleID: app.bundleID, name: app.name, excluded: true) } }
    public func remove(_ app: App) { perform { try $0.setExcluded(bundleID: app.bundleID, name: app.name, excluded: false) } }
    /// The conservative defaults (password managers, Keychain Access), seeded once per database (security review A-02).
    public nonisolated static var defaultApps: [App] { SnippetStore.defaultExcludedApps.map { App(bundleID: $0.bundleID, name: $0.name) } }
    /// Re-adds any default the user removed; other exclusions and custom names are kept.
    public func restoreDefaults() { perform { try $0.restoreDefaultExclusions() } }

    private func perform(notify: Bool = true, _ body: (SnippetStore) throws -> Void) {
        guard !DataOperationLock.isBusy(storeURL) else { error = AppModel.busyMessage; return }
        do {
            let store = try SnippetStore(url: storeURL)
            defer { store.close() }
            try body(store)
            apps = try store.excludedApps().map { App(bundleID: $0.bundleID, name: $0.name) }
            error = nil
            if notify && notifies { ChangeNotification.post() } // the agent reloads its exclusion list
        } catch {
            self.error = UserMessage.text(for: error)
        }
    }
}

/// "Delete All Local Data": removes Keyloom's support folder (database, backups kept by restore, markers). The caller
/// stops the agent first.
public enum LocalData {
    public static var supportDirectory: URL {
        supportDirectory(isolation: TestIsolation.resolve(), home: FileManager.default.homeDirectoryForCurrentUser)
    }

    /// Fail-closed under test isolation, like SnippetStore.defaultURL(): with a marker, only the test database's own
    /// folder (never named "Keyloom", so `erase` refuses it and nothing is deleted); with an invalid marker, a path that
    /// can't exist. Before this, Delete All targeted the real folder even in an isolated session.
    static func supportDirectory(isolation: Result<URL?, TestIsolation.Refusal>, home: URL) -> URL {
        let refused = URL(fileURLWithPath: "/dev/null/keyloom-test-isolation-refused")
        switch isolation {
        case .success(nil): return TestIsolation.supportDirectory(home: home)
        case .success(let test?):
            let folder = test.deletingLastPathComponent()
            // Keep Delete All from touching the review database even when its directory is named "Keyloom".
            return folder.lastPathComponent.caseInsensitiveCompare("Keyloom") == .orderedSame ? refused : folder
        case .failure: return refused
        }
    }

    /// Deletes `directory` and everything in it. Refuses anything but a real directory named "Keyloom" owned by this
    /// user (never follows a symlink). A missing directory is not an error.
    public static func erase(directory: URL = supportDirectory) throws {
        var st = stat()
        guard lstat(directory.path, &st) == 0 else {
            if errno == ENOENT { return }
            throw ValidationError("cannot inspect \(directory.path): errno \(errno)")
        }
        guard directory.lastPathComponent == "Keyloom", (st.st_mode & S_IFMT) == S_IFDIR, st.st_uid == getuid() else {
            throw ValidationError("refusing to delete \(directory.path): not Keyloom's own data folder")
        }
        // Rename first, atomically: the data (and the lock files maintenance holds) become unreachable at once, so no
        // process can lock a new lock file or create a database at the old path while the old one is still being removed.
        let trash = directory.deletingLastPathComponent().appendingPathComponent(".\(directory.lastPathComponent)-deleting-\(UUID().uuidString)")
        guard rename(directory.path, trash.path) == 0 else {
            throw ValidationError("cannot delete \(directory.path): errno \(errno); nothing was deleted")
        }
        do { try FileManager.default.removeItem(at: trash) } // removes symlinks inside, never their targets
        catch { throw ValidationError("Keyloom's data was moved to \(trash.path) but not fully deleted: \(error.localizedDescription). Delete that folder in Finder.") }
    }
}
