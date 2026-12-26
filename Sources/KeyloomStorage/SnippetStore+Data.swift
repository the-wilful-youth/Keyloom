import Foundation
import KeyloomCore
import KeyloomTemplates
import SQLite3

/// A template variable with its v3 flags. `synced`: shared through sync. `sensitive`: left out of archive exports
/// unless named explicitly.
public struct VariableEntry: Equatable, Sendable {
    public var name: String
    public var value: String
    public var synced: Bool
    public var sensitive: Bool

    public init(name: String, value: String, synced: Bool = false, sensitive: Bool = false) {
        self.name = name; self.value = value; self.synced = synced; self.sensitive = sensitive
    }
}

extension SnippetStore {
    // MARK: excluded apps

    /// Apps in which the agent never expands, ordered by name.
    public func excludedApps() throws -> [(bundleID: String, name: String)] {
        try query("SELECT bundle_id, name FROM excluded_apps ORDER BY name COLLATE NOCASE, bundle_id", []) { (Self.text($0, 0), Self.text($0, 1)) }
    }

    static func bundleIDProblem(_ id: String) -> String? {
        guard !id.isEmpty, id.count <= 255,
              !id.unicodeScalars.contains(where: { $0.properties.isWhitespace || $0.properties.generalCategory == .control }) else {
            return "invalid bundle identifier “\(id.prefix(80))”"
        }
        return nil
    }

    public func setExcluded(bundleID: String, name: String, excluded: Bool) throws {
        let id = bundleID.trimmingCharacters(in: .whitespacesAndNewlines)
        if let p = Self.bundleIDProblem(id) { throw StoreError.invalid(p) }
        try transaction {
            if excluded {
                let label = String(name.trimmingCharacters(in: .whitespacesAndNewlines).prefix(SnippetRules.maxNameLength))
                try run("INSERT INTO excluded_apps (bundle_id, name, added_at) VALUES (?, ?, ?) ON CONFLICT(bundle_id) DO UPDATE SET name = excluded.name",
                        [.text(id), .text(label.isEmpty ? id : label), .int(Self.ms(Date()))])
            } else {
                try run("DELETE FROM excluded_apps WHERE bundle_id = ?", [.text(id)])
            }
        }
    }

    // MARK: default exclusions (security review A-02)

    /// Password managers and keychain tools excluded on first use. Every bundle id is verified: Apple's from the installed
    /// apps' Info.plist; 1Password from its MDM guide (support.1password.com/mobile-device-management: preference domain
    /// `com.1password.1password`); Bitwarden from `appId` in bitwarden/clients apps/desktop/electron-builder.json;
    /// KeePassXC from `MACOSX_BUNDLE_IDENTIFIER` in keepassxreboot/keepassxc src/CMakeLists.txt.
    public static let defaultExcludedApps: [(bundleID: String, name: String)] = [
        ("com.apple.Passwords", "Passwords"),
        ("com.apple.keychainaccess", "Keychain Access"),
        ("com.1password.1password", "1Password"),
        ("com.bitwarden.desktop", "Bitwarden"),
        ("org.keepassxc.keepassxc", "KeePassXC"),
    ]

    /// Adds the defaults once per database (new or migrated); later removals by the user are never undone by this.
    func seedDefaultExclusionsIfNeeded() throws {
        guard try scalarInt("SELECT 1 FROM meta WHERE key = 'default_exclusions_seeded'") == nil else { return }
        try transaction {
            try insertDefaultExclusions()
            try run("INSERT OR REPLACE INTO meta (key, value) VALUES ('default_exclusions_seeded', '1')", [])
        }
    }

    /// Settings → "Restore Default Exclusions": re-adds any default the user removed (existing names are kept).
    public func restoreDefaultExclusions() throws {
        try transaction { try insertDefaultExclusions() }
    }

    private func insertDefaultExclusions() throws {
        for app in Self.defaultExcludedApps {
            try run("INSERT OR IGNORE INTO excluded_apps (bundle_id, name, added_at) VALUES (?, ?, ?)",
                    [.text(app.bundleID), .text(app.name), .int(Self.ms(Date()))])
        }
    }

    // MARK: variable flags

    /// Sets a variable's value and flags in one transaction (security review A-06); nil keeps the current flag
    /// (false for a new variable). One upsert, so the sync trigger only ever sees the final flags: a value marked
    /// sensitive is never journaled, not even transiently.
    public func setVariable(_ name: String, to value: String, synced: Bool?, sensitive: Bool?) throws {
        try Self.checkVariable(name, value)
        try transaction {
            let current = try query("SELECT synced, sensitive FROM variables WHERE name = ? AND deleted = 0", [.text(name)]) {
                (sqlite3_column_int64($0, 0) != 0, sqlite3_column_int64($0, 1) != 0)
            }.first
            let syncedFlag = synced ?? current?.0 ?? false
            let sensitiveFlag = sensitive ?? current?.1 ?? false
            try run("""
                INSERT INTO variables (name, value, modified_at, device_id, synced, sensitive) VALUES (?, ?, ?, ?, ?, ?)
                ON CONFLICT(name) DO UPDATE SET value = excluded.value, modified_at = excluded.modified_at, device_id = excluded.device_id,
                  deleted = 0, revision = revision + 1, synced = excluded.synced, sensitive = excluded.sensitive
                """, [.text(name), .text(value), .int(Self.ms(Date())), .text(deviceID), .int(syncedFlag ? 1 : 0), .int(sensitiveFlag ? 1 : 0)])
        }
    }

    /// Live variables with their flags, ordered by name. `variables()` stays the plain name → value map.
    public func variableEntries() throws -> [VariableEntry] {
        try query("SELECT name, value, synced, sensitive FROM variables WHERE deleted = 0 ORDER BY name", []) {
            VariableEntry(name: Self.text($0, 0), value: Self.text($0, 1), synced: sqlite3_column_int64($0, 2) != 0,
                          sensitive: sqlite3_column_int64($0, 3) != 0)
        }
    }

    /// A flag change counts as an edit (revision + 1), so it syncs. Turning `synced` on queues the variable for sync;
    /// turning it off stops sending it (peers keep their copy).
    public func setVariableFlags(name: String, synced: Bool, sensitive: Bool) throws {
        try transaction {
            try run("""
                UPDATE variables SET synced = ?, sensitive = ?, revision = revision + 1, modified_at = ?, device_id = ?
                WHERE name = ? AND deleted = 0 AND (synced != ? OR sensitive != ?)
                """, [.int(synced ? 1 : 0), .int(sensitive ? 1 : 0), .int(Self.ms(Date())), .text(deviceID), .text(name),
                      .int(synced ? 1 : 0), .int(sensitive ? 1 : 0)])
            if sqlite3_changes(db) == 0, try scalarInt("SELECT 1 FROM variables WHERE name = ? AND deleted = 0", [.text(name)]) == nil {
                throw StoreError.notFound("variable \(name)")
            }
        }
    }

    // MARK: selective export

    /// Builds an archive. `snippetIDs` nil = every live snippet. Folders: those used by the exported snippets, plus
    /// every snippet-less folder when `includeEmptyFolders`. Variables: exactly the live ones named in `variableNames`
    /// (sensitive ones are therefore only exported when explicitly named). Counters: all, when `includeCounters`.
    public func exportArchive(snippetIDs: Set<UUID>? = nil, includeEmptyFolders: Bool = true, variableNames: Set<String> = [],
                              includeCounters: Bool = false) throws -> SnippetArchive {
        var snippets = try all()
        if let snippetIDs { snippets = snippets.filter { snippetIDs.contains($0.id) } }
        var folderNames = Set(snippets.compactMap(\.folder))
        if includeEmptyFolders {
            let used = Set(try query("SELECT DISTINCT folder_id FROM snippets WHERE deleted = 0 AND folder_id IS NOT NULL", []) { Self.text($0, 0) })
            for f in try folders() where !used.contains(f.id.uuidString) { folderNames.insert(f.name) }
        }
        let variables = try variableEntries().filter { variableNames.contains($0.name) }
        let counters = includeCounters ? try counters() : []
        return SnippetArchive(
            snippets: snippets,
            folders: folderNames.sorted { $0.localizedCaseInsensitiveCompare($1) == .orderedAscending },
            variables: variables.isEmpty ? nil : Dictionary(variables.map { ($0.name, $0.value) }, uniquingKeysWith: { a, _ in a }),
            counters: includeCounters ? Dictionary(counters.map { ($0.name, $0.value) }, uniquingKeysWith: { a, _ in a }) : nil,
            metadata: .init(selective: snippetIDs != nil))
    }

    // MARK: backup and restore

    /// Consistent online copy (sqlite3_backup) to `url`, created owner-only (0600) and moved into place atomically.
    /// Fails if `url` exists unless replacement was confirmed. Sensitive variables are removed from the copy unless
    /// `includeSensitiveVariables` (security review S-18). Copies the file as it is on disk: a read-only store of an older
    /// schema produces a copy of that schema, and the source file is never written. Refuses a target in the source
    /// database's folder or the real data folder (`backupTargetProblem`).
    public func backup(to url: URL, includeSensitiveVariables: Bool = false, replacingExisting: Bool = false) throws {
        guard let target = Self.resolved(url) else { throw StoreError.invalid("cannot resolve \(url.deletingLastPathComponent().path)") }
        if let problem = Self.backupTargetProblem(target, source: self.url, home: FileManager.default.homeDirectoryForCurrentUser) {
            throw StoreError.invalid(problem)
        }
        try writeBackup(to: target, includeSensitiveVariables: includeSensitiveVariables, replacingExisting: replacingExisting)
    }

    /// Defect D-3: a saved backup must never land next to a database or in the real data folder, where it could replace
    /// the live (or, while isolated, the real) database without a before-restore copy, or a held lock file
    /// (DatabaseMaintenanceLock: never unlinked while held). Folders compared resolved and case-insensitively, as
    /// TestIsolation does. Pure apart from `realpath`; `home` injectable for tests.
    static func backupTargetProblem(_ target: URL, source: URL, home: URL) -> String? {
        func canonical(_ dir: URL) -> String {
            guard let real = realpath(dir.path, nil) else { return dir.standardizedFileURL.path.lowercased() }
            defer { free(real) }
            return String(cString: real).lowercased()
        }
        let folder = canonical(target.deletingLastPathComponent())
        if folder == canonical(source.deletingLastPathComponent()) { return "a backup cannot be saved in the database's own folder" }
        if folder == canonical(TestIsolation.supportDirectory(home: home)) { return "a backup cannot be saved in Keyloom's data folder" }
        return nil
    }

    /// The copy itself, without the folder rule: also keeps the pre-migration copy next to the database.
    func writeBackup(to url: URL, includeSensitiveVariables: Bool, replacingExisting: Bool) throws {
        guard let target = Self.resolved(url) else { throw StoreError.invalid("cannot resolve \(url.deletingLastPathComponent().path)") }
        guard target != self.url else { throw StoreError.invalid("a backup cannot replace its source database") }
        if let sourceStamp = Self.fileStamp(self.url), Self.fileStamp(target)?.isSameFile(as: sourceStamp) == true {
            throw StoreError.invalid("a backup cannot replace its source database")
        }
        if !replacingExisting, FileManager.default.fileExists(atPath: target.path) {
            throw StoreError.conflict("\(target.path) already exists")
        }
        let strip = !includeSensitiveVariables && fileSchemaVersion >= 3 // older schemas have no sensitive flag
        // A stripped copy is built in the database's private folder, so the target folder (maybe cloud-synced) never
        // holds the unstripped copy or its journal.
        let temp = try OwnerOnlyFile.createTemp(near: strip ? self.url : target)
        var staged: URL? // the stripped copy next to the target, when the private folder is on another volume
        do {
            var dest: OpaquePointer?
            defer { sqlite3_close_v2(dest) }
            guard sqlite3_open_v2(temp.path, &dest, SQLITE_OPEN_READWRITE | SQLITE_OPEN_NOFOLLOW, nil) == SQLITE_OK,
                  let backup = sqlite3_backup_init(dest, "main", fileDB ?? db, "main") else {
                throw StoreError.sqlite(code: sqlite3_errcode(dest), message: dest.map { String(cString: sqlite3_errmsg($0)) } ?? "backup failed")
            }
            let step = sqlite3_backup_step(backup, -1)
            let finish = sqlite3_backup_finish(backup)
            guard step == SQLITE_DONE, finish == SQLITE_OK else {
                throw StoreError.sqlite(code: step == SQLITE_DONE ? finish : step, message: String(cString: sqlite3_errmsg(dest)))
            }
            // Self-contained file: no journal next to it.
            sqlite3_exec(dest, "PRAGMA journal_mode = DELETE", nil, nil, nil)
            if strip {
                // SA3-2: conflict copies carry the value and synced hashes digest it, whenever the variable became sensitive;
                // removed explicitly rather than relying on the erase trigger (which keeps remote_hash).
                let sensitiveNames = "SELECT name FROM variables WHERE sensitive = 1"
                guard sqlite3_exec(dest, """
                    PRAGMA secure_delete = ON;
                    DELETE FROM sync_conflicts WHERE kind = 'variable' AND record_id IN (\(sensitiveNames));
                    DELETE FROM sync_state WHERE kind = 'variable' AND record_id IN (\(sensitiveNames));
                    DELETE FROM variables WHERE sensitive = 1
                    """, nil, nil, nil) == SQLITE_OK else {
                    throw StoreError.sqlite(code: sqlite3_errcode(dest), message: String(cString: sqlite3_errmsg(dest)))
                }
            }
            func install(_ file: URL) -> Int32 { replacingExisting ? rename(file.path, target.path) : link(file.path, target.path) }
            var installed = install(temp)
            if installed != 0 && errno == EXDEV {
                let copy = try OwnerOnlyFile.createTemp(near: target)
                staged = copy
                try OwnerOnlyFile.write(try Data(contentsOf: temp), to: copy)
                installed = install(copy)
            }
            guard installed == 0 else { throw StoreError.conflict("cannot save \(target.path): errno \(errno)") }
            unlink(temp.path)
            if let staged { unlink(staged.path) }
        } catch {
            unlink(temp.path)
            if let staged { unlink(staged.path) }
            throw error
        }
    }
}
