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

    public func setExcluded(bundleID: String, name: String, excluded: Bool) throws {
        let id = bundleID.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !id.isEmpty, id.count <= 255,
              !id.unicodeScalars.contains(where: { $0.properties.isWhitespace || $0.properties.generalCategory == .control }) else {
            throw StoreError.invalid("invalid bundle identifier “\(bundleID)”")
        }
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

    // MARK: variable flags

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
    /// Fails if `url` exists. Sensitive variables are removed from the copy (securely) unless
    /// `includeSensitiveVariables` (security review S-18). Copies the file as it is on disk: a read-only store of an older
    /// schema produces a copy of that schema, and the source file is never written.
    public func backup(to url: URL, includeSensitiveVariables: Bool = false) throws {
        guard let target = Self.resolved(url) else { throw StoreError.invalid("cannot resolve \(url.deletingLastPathComponent().path)") }
        if FileManager.default.fileExists(atPath: target.path) { throw StoreError.conflict("\(target.path) already exists") }
        let temp = try OwnerOnlyFile.createTemp(near: target)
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
            if !includeSensitiveVariables && fileSchemaVersion >= 3 { // older schemas have no sensitive flag
                guard sqlite3_exec(dest, "PRAGMA secure_delete = ON; DELETE FROM variables WHERE sensitive = 1", nil, nil, nil) == SQLITE_OK else {
                    throw StoreError.sqlite(code: sqlite3_errcode(dest), message: String(cString: sqlite3_errmsg(dest)))
                }
            }
            guard link(temp.path, target.path) == 0 else { throw StoreError.conflict("cannot create \(target.path): errno \(errno)") }
            unlink(temp.path)
        } catch {
            unlink(temp.path)
            throw error
        }
    }

    /// Checks a backup without changing it: read-only open, quick_check, a known schema (1…current).
    public static func validateBackup(at url: URL) throws -> (snippets: Int, folders: Int, schema: Int) {
        guard let path = resolved(url)?.path, FileManager.default.fileExists(atPath: path) else { throw StoreError.notFound(url.path) }
        var db: OpaquePointer?
        defer { sqlite3_close_v2(db) }
        guard sqlite3_open_v2(path, &db, SQLITE_OPEN_READONLY | SQLITE_OPEN_NOFOLLOW, nil) == SQLITE_OK else {
            throw StoreError.corrupt(db.map { String(cString: sqlite3_errmsg($0)) } ?? "cannot open backup")
        }
        func scalar(_ sql: String) throws -> (Int64?, String?) {
            var st: OpaquePointer?
            defer { sqlite3_finalize(st) }
            var rc = sqlite3_prepare_v2(db, sql, -1, &st, nil)
            if rc == SQLITE_OK { rc = sqlite3_step(st) }
            guard rc == SQLITE_ROW || rc == SQLITE_DONE else {
                let m = String(cString: sqlite3_errmsg(db))
                let primary = rc & 0xFF
                throw primary == SQLITE_CORRUPT || primary == SQLITE_NOTADB ? StoreError.corrupt(m) : StoreError.invalid("not a Keyloom database: \(m)")
            }
            guard rc == SQLITE_ROW, sqlite3_column_type(st, 0) != SQLITE_NULL else { return (nil, nil) }
            return (sqlite3_column_int64(st, 0), text(st!, 0))
        }
        let check = try scalar("PRAGMA quick_check").1
        guard check == "ok" else { throw StoreError.corrupt(check ?? "quick_check returned nothing") }
        let schema = Int(try scalar("PRAGMA user_version").0 ?? 0)
        guard schema >= 1 else { throw StoreError.invalid("not a Keyloom database (schema 0)") }
        guard schema <= schemaVersion else { throw StoreError.newerSchema(found: schema, supported: schemaVersion) }
        let snippets = Int(try scalar("SELECT count(*) FROM snippets WHERE deleted = 0").0 ?? 0)
        let folders = schema >= 2
            ? Int(try scalar("SELECT count(*) FROM folders WHERE deleted = 0").0 ?? 0)
            : Int(try scalar("SELECT count(DISTINCT lower(trim(folder))) FROM snippets WHERE deleted = 0 AND trim(folder) != ''").0 ?? 0)
        return (snippets, folders, schema)
    }

    /// A restored file rolls the change journal back (or comes from another Mac). Under its old device id its new edits
    /// would reuse bundle sequences peers already passed (silently skipped) or clone another Mac's identity, so it
    /// becomes a new sync device; its journal is re-exported in full and peers find the records unchanged.
    static func freshSyncIdentity(_ url: URL) throws {
        var db: OpaquePointer?
        defer { sqlite3_close_v2(db) }
        guard sqlite3_open_v2(url.path, &db, SQLITE_OPEN_READWRITE | SQLITE_OPEN_NOFOLLOW, nil) == SQLITE_OK,
              sqlite3_exec(db, "UPDATE meta SET value = lower(hex(randomblob(16))) WHERE key = 'device_id'", nil, nil, nil) == SQLITE_OK else {
            throw StoreError.sqlite(code: sqlite3_errcode(db), message: db.map { String(cString: sqlite3_errmsg($0)) } ?? "cannot open the copy")
        }
    }

    /// Validates `backup`, keeps the live database as `<name>.before-restore-<timestamp>` (a hard link: never deleted,
    /// never copied over) and atomically renames a 0600 copy of the backup over `live`. Returns the kept file.
    /// The live path never disappears, so a concurrent opener sees either the old or the restored database.
    /// Close other writers first; a pending rollback journal makes this refuse rather than risk applying it to the backup.
    @discardableResult
    public static func restore(from backup: URL, to live: URL = defaultURL()) throws -> URL {
        _ = try validateBackup(at: backup)
        guard let target = resolved(live), FileManager.default.fileExists(atPath: target.path) else { throw StoreError.notFound(live.path) }
        if FileManager.default.fileExists(atPath: target.path + "-journal") || FileManager.default.fileExists(atPath: target.path + "-wal") {
            throw StoreError.conflict("the live database has a pending journal; close Keyloom and its agent, then try again")
        }
        let temp = try OwnerOnlyFile.createTemp(near: target)
        do {
            try OwnerOnlyFile.write(try Data(contentsOf: backup), to: temp)
            _ = try validateBackup(at: temp) // the copy, not just the source
            try freshSyncIdentity(temp)
        } catch {
            unlink(temp.path)
            throw error
        }
        let stamp = ISO8601DateFormatter.string(from: Date(), timeZone: .current, formatOptions: [.withYear, .withMonth, .withDay, .withTime])
            .replacingOccurrences(of: ":", with: "")
        var kept = URL(fileURLWithPath: target.path + ".before-restore-\(stamp)")
        var n = 1
        while true {
            if link(target.path, kept.path) == 0 { break }
            guard errno == EEXIST, n < 100 else {
                unlink(temp.path)
                throw StoreError.sqlite(code: SQLITE_CANTOPEN, message: "cannot keep the current database: errno \(errno)")
            }
            n += 1
            kept = URL(fileURLWithPath: target.path + ".before-restore-\(stamp)-\(n)")
        }
        guard rename(temp.path, target.path) == 0 else {
            let e = errno
            unlink(temp.path)
            throw StoreError.sqlite(code: SQLITE_CANTOPEN, message: "cannot install the backup: errno \(e) (the current database is unchanged)")
        }
        return kept
    }
}
