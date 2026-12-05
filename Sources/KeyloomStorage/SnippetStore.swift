import Foundation
import KeyloomCore
import SQLite3

public enum StoreError: Error, Equatable, CustomStringConvertible {
    case corrupt(String)
    case newerSchema(found: Int, supported: Int)
    case notFound(String)
    case conflict(String)
    case invalid(String)
    case sqlite(code: Int32, message: String)

    public var description: String {
        switch self {
        case .corrupt(let m): return "database is corrupt: \(m)"
        case .newerSchema(let f, let s): return "database schema v\(f) is newer than this build supports (v\(s))"
        case .notFound(let m): return "not found: \(m)"
        case .conflict(let m): return "conflict: \(m)"
        case .invalid(let m): return "invalid: \(m)"
        case .sqlite(let c, let m): return "SQLite error \(c): \(m)"
        }
    }
}

/// One SQLite connection. Not thread-safe: use from one thread, open per task, close when done
/// (the agent opens one per reload; the CLI one per command).
public final class SnippetStore {
    public static let schemaVersion = 1
    public let url: URL
    private var db: OpaquePointer?
    private var statements: [String: OpaquePointer] = [:]
    public private(set) var deviceID = ""

    /// `KEYLOOM_DB` overrides the location (tests, benchmark datasets).
    public static func defaultURL() -> URL {
        if let p = ProcessInfo.processInfo.environment["KEYLOOM_DB"], !p.isEmpty { return URL(fileURLWithPath: p) }
        return FileManager.default.homeDirectoryForCurrentUser
            .appendingPathComponent("Library/Application Support/Keyloom/keyloom.sqlite3")
    }

    /// Opens (creating if needed), checks integrity and migrates.
    public init(url: URL = SnippetStore.defaultURL(), checkIntegrity: Bool = true) throws {
        let requestedDir = url.deletingLastPathComponent()
        try FileManager.default.createDirectory(at: requestedDir, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        guard let url = Self.resolved(url) else { throw StoreError.sqlite(code: SQLITE_CANTOPEN, message: "cannot resolve \(requestedDir.path)") }
        self.url = url
        let flags = SQLITE_OPEN_READWRITE | SQLITE_OPEN_CREATE | SQLITE_OPEN_NOFOLLOW | SQLITE_OPEN_FULLMUTEX
        let rc = sqlite3_open_v2(url.path, &db, flags, nil)
        guard rc == SQLITE_OK else {
            let msg = db.map { String(cString: sqlite3_errmsg($0)) } ?? "open failed"
            sqlite3_close(db); db = nil
            throw StoreError.sqlite(code: rc, message: msg)
        }
        do {
            // Owner-only. SQLite creates its journal with the database file's permissions.
            chmod(url.path, 0o600)
            try exec("PRAGMA busy_timeout = 5000")
            // Overwrite deleted content on disk, so deleted snippets don't linger in free pages.
            try exec("PRAGMA secure_delete = ON")
            try exec("PRAGMA journal_mode = DELETE") // see docs/PHASE1.md: WAL brings no benefit for this access pattern
            if checkIntegrity { try quickCheck() }
            try migrate()
            deviceID = try scalarText("SELECT value FROM meta WHERE key = 'device_id'") ?? ""
        } catch {
            close()
            throw error
        }
    }

    deinit { close() }

    /// NOFOLLOW refuses a symlinked database file, so directory symlinks (e.g. /var → /private/var) are resolved first.
    /// realpath, not resolvingSymlinksInPath: Foundation re-strips /private, reintroducing the symlink.
    /// Identity, size and change times of the database file: one `lstat`, no open. Every committed write changes
    /// mtime (and repair replaces the inode), so equal stamps mean nothing to re-read.
    public struct FileStamp: Equatable, Sendable {
        let device, inode, size, mtimeNs, ctimeNs: Int64
    }

    public static func fileStamp(_ url: URL = defaultURL()) -> FileStamp? {
        guard let path = resolved(url)?.path else { return nil }
        var st = stat()
        guard lstat(path, &st) == 0 else { return nil }
        func ns(_ t: timespec) -> Int64 { Int64(t.tv_sec) * 1_000_000_000 + Int64(t.tv_nsec) }
        return FileStamp(device: Int64(st.st_dev), inode: Int64(st.st_ino), size: Int64(st.st_size),
                         mtimeNs: ns(st.st_mtimespec), ctimeNs: ns(st.st_ctimespec))
    }

    static func resolved(_ url: URL) -> URL? {
        guard let real = realpath(url.deletingLastPathComponent().path, nil) else { return nil }
        defer { free(real) }
        return URL(fileURLWithPath: String(cString: real), isDirectory: true).appendingPathComponent(url.lastPathComponent)
    }

    public func close() {
        for s in statements.values { sqlite3_finalize(s) }
        statements.removeAll()
        if let db { sqlite3_close_v2(db) }
        db = nil
    }

    // MARK: schema

    private static let migrations: [String] = [
        // v1
        """
        CREATE TABLE snippets (
          id TEXT PRIMARY KEY NOT NULL,
          name TEXT NOT NULL,
          shortcut TEXT NOT NULL,
          content TEXT NOT NULL,
          description TEXT,
          folder TEXT,
          trigger TEXT NOT NULL DEFAULT 'immediate' CHECK (trigger IN ('immediate','delimiter')),
          enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0,1)),
          created_at INTEGER NOT NULL,
          modified_at INTEGER NOT NULL,
          revision INTEGER NOT NULL DEFAULT 1,
          device_id TEXT NOT NULL,
          deleted INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0,1))
        ) STRICT;
        CREATE UNIQUE INDEX snippets_live_shortcut ON snippets(shortcut) WHERE deleted = 0;
        CREATE INDEX snippets_live_folder ON snippets(folder) WHERE deleted = 0;
        CREATE TABLE meta (key TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL) STRICT;
        INSERT INTO meta (key, value) VALUES ('device_id', lower(hex(randomblob(16))));
        """,
    ]

    public func currentSchemaVersion() throws -> Int { Int(try scalarInt("PRAGMA user_version") ?? 0) }

    private func migrate() throws {
        let found = try currentSchemaVersion()
        if found > Self.migrations.count { throw StoreError.newerSchema(found: found, supported: Self.migrations.count) }
        guard found < Self.migrations.count else { return }
        try transaction {
            // Re-read inside the write lock: another process may have migrated meanwhile.
            let v = try currentSchemaVersion()
            for (i, sql) in Self.migrations.enumerated() where i >= v { try exec(sql) }
            try exec("PRAGMA user_version = \(Self.migrations.count)")
        }
    }

    public func quickCheck() throws {
        let result: String?
        do { result = try scalarText("PRAGMA quick_check") } catch let e as StoreError {
            if case .sqlite(let code, let m) = e, code == SQLITE_CORRUPT || code == SQLITE_NOTADB { throw StoreError.corrupt(m) }
            throw e
        }
        guard result == "ok" else { throw StoreError.corrupt(result ?? "quick_check returned nothing") }
    }

    // MARK: reads

    private static let columns = "id, name, shortcut, content, description, folder, trigger, enabled, created_at, modified_at, revision"

    /// Live snippets ordered by shortcut.
    public func all(folder: String? = nil) throws -> [Snippet] {
        if let folder {
            return try query("SELECT \(Self.columns) FROM snippets WHERE deleted = 0 AND folder = ? ORDER BY shortcut", [.text(folder)], row: Self.snippet)
        }
        return try query("SELECT \(Self.columns) FROM snippets WHERE deleted = 0 ORDER BY shortcut", [], row: Self.snippet)
    }

    /// By full UUID or by exact shortcut.
    public func find(_ ref: String) throws -> Snippet? {
        if let id = UUID(uuidString: ref) {
            return try query("SELECT \(Self.columns) FROM snippets WHERE deleted = 0 AND id = ?", [.text(id.uuidString)], row: Self.snippet).first
        }
        return try query("SELECT \(Self.columns) FROM snippets WHERE deleted = 0 AND shortcut = ?", [.text(ref)], row: Self.snippet).first
    }

    /// Case-insensitive substring search over name, shortcut, content, description and folder.
    public func search(_ text: String) throws -> [Snippet] {
        let escaped = text.replacingOccurrences(of: "\\", with: "\\\\").replacingOccurrences(of: "%", with: "\\%")
            .replacingOccurrences(of: "_", with: "\\_")
        let p = Value.text("%\(escaped)%")
        return try query("""
            SELECT \(Self.columns) FROM snippets WHERE deleted = 0 AND (
              name LIKE ?1 ESCAPE '\\' OR shortcut LIKE ?1 ESCAPE '\\' OR content LIKE ?1 ESCAPE '\\'
              OR description LIKE ?1 ESCAPE '\\' OR folder LIKE ?1 ESCAPE '\\')
            ORDER BY shortcut
            """, [p], row: Self.snippet)
    }

    /// What the agent needs: enabled live snippets, minimal columns.
    public func indexEntries() throws -> [ShortcutIndex.Entry] {
        try query("SELECT shortcut, content, trigger FROM snippets WHERE deleted = 0 AND enabled = 1", []) { s in
            ShortcutIndex.Entry(shortcut: Self.text(s, 0), expansion: Self.text(s, 1), trigger: Trigger(rawValue: Self.text(s, 2)) ?? .immediate)
        }
    }

    public func counts() throws -> (live: Int, enabled: Int, tombstones: Int) {
        let r = try query("SELECT COALESCE(SUM(deleted = 0), 0), COALESCE(SUM(deleted = 0 AND enabled = 1), 0), COALESCE(SUM(deleted = 1), 0) FROM snippets", []) {
            (Int(sqlite3_column_int64($0, 0)), Int(sqlite3_column_int64($0, 1)), Int(sqlite3_column_int64($0, 2)))
        }
        return r.first ?? (0, 0, 0)
    }

    // MARK: writes (each in its own IMMEDIATE transaction: the conflict check and the write see the same data)

    public func insert(_ s: Snippet) throws {
        try transaction { try insertLocked(s) }
    }

    /// Optimistic concurrency: fails with `.conflict` if the stored revision isn't `s.revision`.
    /// Returns the stored snippet (revision + 1, new modifiedAt).
    @discardableResult
    public func update(_ s: Snippet) throws -> Snippet {
        try transaction {
            try validate(s)
            try checkConflicts(for: s, excluding: s.id)
            var out = s
            out.revision = s.revision + 1
            out.modifiedAt = Date()
            try run("""
                UPDATE snippets SET name = ?, shortcut = ?, content = ?, description = ?, folder = ?, trigger = ?, enabled = ?,
                  modified_at = ?, revision = ?, device_id = ? WHERE id = ? AND revision = ? AND deleted = 0
                """, [.text(out.name), .text(out.shortcut), .text(out.content), .optText(out.description), .optText(out.folder),
                      .text(out.trigger.rawValue), .int(out.enabled ? 1 : 0), .int(Self.ms(out.modifiedAt)), .int(Int64(out.revision)),
                      .text(deviceID), .text(s.id.uuidString), .int(Int64(s.revision))])
            if sqlite3_changes(db) == 0 {
                let exists = try scalarInt("SELECT revision FROM snippets WHERE id = ? AND deleted = 0", [.text(s.id.uuidString)])
                if let current = exists { throw StoreError.conflict("snippet changed elsewhere (revision \(current), expected \(s.revision))") }
                throw StoreError.notFound(s.id.uuidString)
            }
            return out
        }
    }

    /// Tombstone: keeps id/revision/timestamps for future sync, erases name, content and description.
    public func delete(id: UUID) throws {
        try transaction {
            try run("""
                UPDATE snippets SET deleted = 1, name = '', content = '', description = NULL, folder = NULL,
                  revision = revision + 1, modified_at = ?, device_id = ? WHERE id = ? AND deleted = 0
                """, [.int(Self.ms(Date())), .text(deviceID), .text(id.uuidString)])
            if sqlite3_changes(db) == 0 { throw StoreError.notFound(id.uuidString) }
        }
    }

    /// Moves every live snippet in `folder` to `newName` (nil or blank: no folder), in one transaction. Each moved row's
    /// revision is bumped, as for any edit. Returns the number of snippets moved.
    @discardableResult
    public func renameFolder(_ folder: String, to newName: String?) throws -> Int {
        let trimmed = newName?.trimmingCharacters(in: .whitespacesAndNewlines)
        let target = (trimmed?.isEmpty ?? true) ? nil : trimmed
        if let t = target, t.count > SnippetRules.maxFolderLength {
            throw StoreError.invalid("folder is longer than \(SnippetRules.maxFolderLength) characters")
        }
        return try transaction {
            try run("""
                UPDATE snippets SET folder = ?, revision = revision + 1, modified_at = ?, device_id = ?
                WHERE deleted = 0 AND folder = ?
                """, [.optText(target), .int(Self.ms(Date())), .text(deviceID), .text(folder)])
            return Int(sqlite3_changes(db))
        }
    }

    private struct DryRunRollback: Error {}

    /// All-or-nothing: every snippet is validated and conflict-checked (against the database and each other) before commit.
    /// `dryRun` runs the identical checks and inserts, then rolls back.
    public func importSnippets(_ snippets: [Snippet], dryRun: Bool = false) throws {
        do { try importLocked(snippets, dryRun: dryRun) } catch is DryRunRollback {}
    }

    private func importLocked(_ snippets: [Snippet], dryRun: Bool) throws {
        try transaction {
            for s in snippets { try validate(s) }
            let ids = Set(snippets.map(\.id))
            if ids.count != snippets.count { throw StoreError.conflict("archive contains duplicate ids") }
            let taken = try query("SELECT id FROM snippets", []) { Self.text($0, 0) }
            if let clash = taken.first(where: { UUID(uuidString: $0).map(ids.contains) ?? false }) {
                throw StoreError.conflict("id \(clash) already exists in the database")
            }
            let existing = try query("SELECT shortcut, trigger FROM snippets WHERE deleted = 0", []) {
                (shortcut: Self.text($0, 0), trigger: Trigger(rawValue: Self.text($0, 1)) ?? .immediate)
            }
            let incoming = snippets.map { (shortcut: $0.shortcut, trigger: $0.trigger) }
            let found = SnippetRules.conflicts(in: existing + incoming, focus: Set(incoming.map(\.shortcut)))
            if !found.isEmpty {
                throw StoreError.conflict(found.prefix(10).map(\.description).joined(separator: "; ") + (found.count > 10 ? " (+\(found.count - 10) more)" : ""))
            }
            for s in snippets { try insertRow(s) }
            if dryRun { throw DryRunRollback() }
        }
    }

    // MARK: recovery

    /// Reads whatever live rows can still be read from a damaged database. Two passes, merged by id:
    /// a table scan in rowid order (stops at the first bad page) and point lookups by rowid (skips bad leaf pages).
    /// Nothing is recoverable this way if the table's root page is damaged; restore from `keyloom export` then.
    public static func salvage(from url: URL) -> [Snippet] {
        var db: OpaquePointer?
        guard let path = resolved(url)?.path, sqlite3_open_v2(path, &db, SQLITE_OPEN_READONLY | SQLITE_OPEN_NOFOLLOW, nil) == SQLITE_OK else {
            sqlite3_close(db); return []
        }
        defer { sqlite3_close(db) }
        var found: [UUID: Snippet] = [:]
        func collect(_ stmt: OpaquePointer) {
            let s = snippet(stmt)
            if sqlite3_column_int64(stmt, 11) == 0, (try? SnippetRules.validate(s)) != nil { found[s.id] = s }
        }
        var scan: OpaquePointer?, probe: OpaquePointer?
        defer { sqlite3_finalize(scan); sqlite3_finalize(probe) }
        var maxRowid: Int64 = 0
        if sqlite3_prepare_v2(db, "SELECT \(columns), deleted, rowid FROM snippets NOT INDEXED", -1, &scan, nil) == SQLITE_OK {
            while sqlite3_step(scan) == SQLITE_ROW { collect(scan!); maxRowid = max(maxRowid, sqlite3_column_int64(scan, 12)) }
        }
        if sqlite3_prepare_v2(db, "SELECT \(columns), deleted FROM snippets WHERE rowid = ?", -1, &probe, nil) == SQLITE_OK {
            // Rowids are dense here (no explicit rowids, rare deletes): probe past the last hit, give up after 1,000 misses.
            var rowid: Int64 = 1, misses = 0
            while misses < 1_000 && rowid < 10_000_000 {
                sqlite3_bind_int64(probe, 1, rowid)
                if sqlite3_step(probe) == SQLITE_ROW { collect(probe!); misses = 0 } else if rowid > maxRowid { misses += 1 }
                sqlite3_reset(probe)
                rowid += 1
            }
        }
        return found.values.sorted { $0.shortcut < $1.shortcut }
    }

    // MARK: private helpers

    private func validate(_ s: Snippet) throws {
        do { try SnippetRules.validate(s) } catch let e as ValidationError { throw StoreError.invalid("\(s.shortcut): \(e.description)") }
    }

    private func checkConflicts(for s: Snippet, excluding id: UUID?) throws {
        let others = try query("SELECT shortcut, trigger FROM snippets WHERE deleted = 0 AND id != ?", [.text(id?.uuidString ?? "")]) {
            (shortcut: Self.text($0, 0), trigger: Trigger(rawValue: Self.text($0, 1)) ?? .immediate)
        }
        let found = SnippetRules.conflicts(in: others + [(s.shortcut, s.trigger)], focus: [s.shortcut])
        if let first = found.first { throw StoreError.conflict(first.description) }
    }

    private func insertLocked(_ s: Snippet) throws {
        try validate(s)
        try checkConflicts(for: s, excluding: nil)
        if try scalarInt("SELECT 1 FROM snippets WHERE id = ?", [.text(s.id.uuidString)]) != nil { throw StoreError.conflict("id \(s.id) already exists") }
        try insertRow(s)
    }

    private func insertRow(_ s: Snippet) throws {
        try run("""
            INSERT INTO snippets (id, name, shortcut, content, description, folder, trigger, enabled, created_at, modified_at, revision, device_id)
            VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
            """, [.text(s.id.uuidString), .text(s.name), .text(s.shortcut), .text(s.content), .optText(s.description), .optText(s.folder),
                  .text(s.trigger.rawValue), .int(s.enabled ? 1 : 0), .int(Self.ms(s.createdAt)), .int(Self.ms(s.modifiedAt)),
                  .int(Int64(s.revision)), .text(deviceID)])
    }

    private var inTransaction = false

    private func transaction<T>(_ body: () throws -> T) throws -> T {
        precondition(!inTransaction, "nested transaction")
        try exec("BEGIN IMMEDIATE")
        inTransaction = true
        defer { inTransaction = false }
        do {
            let r = try body()
            try exec("COMMIT")
            return r
        } catch {
            try? exec("ROLLBACK")
            throw error
        }
    }

    enum Value { case text(String), optText(String?), int(Int64) }

    private func exec(_ sql: String) throws {
        var err: UnsafeMutablePointer<CChar>?
        let rc = sqlite3_exec(db, sql, nil, nil, &err)
        if rc != SQLITE_OK {
            let m = err.map { String(cString: $0) } ?? "exec failed"
            sqlite3_free(err)
            throw mapError(rc, m)
        }
    }

    private func mapError(_ rc: Int32, _ m: String) -> StoreError {
        let primary = rc & 0xFF
        if primary == SQLITE_CORRUPT || primary == SQLITE_NOTADB { return .corrupt(m) }
        if primary == SQLITE_CONSTRAINT { return .conflict(m) }
        return .sqlite(code: rc, message: m)
    }

    /// Prepared statements are cached per connection and reset after each use.
    private func prepared(_ sql: String) throws -> OpaquePointer {
        if let s = statements[sql] { return s }
        var s: OpaquePointer?
        let rc = sqlite3_prepare_v2(db, sql, -1, &s, nil)
        guard rc == SQLITE_OK, let s else { throw mapError(rc, String(cString: sqlite3_errmsg(db))) }
        statements[sql] = s
        return s
    }

    private static let transient = unsafeBitCast(-1, to: sqlite3_destructor_type.self)

    private func bind(_ s: OpaquePointer, _ values: [Value]) {
        for (i, v) in values.enumerated() {
            let idx = Int32(i + 1)
            switch v {
            case .text(let t): sqlite3_bind_text(s, idx, t, -1, Self.transient)
            case .optText(let t): if let t { sqlite3_bind_text(s, idx, t, -1, Self.transient) } else { sqlite3_bind_null(s, idx) }
            case .int(let n): sqlite3_bind_int64(s, idx, n)
            }
        }
    }

    private func query<T>(_ sql: String, _ values: [Value], row: (OpaquePointer) -> T) throws -> [T] {
        let s = try prepared(sql)
        defer { sqlite3_reset(s); sqlite3_clear_bindings(s) }
        bind(s, values)
        var out: [T] = []
        while true {
            let rc = sqlite3_step(s)
            if rc == SQLITE_ROW { out.append(row(s)); continue }
            if rc == SQLITE_DONE { return out }
            throw mapError(rc, String(cString: sqlite3_errmsg(db)))
        }
    }

    private func run(_ sql: String, _ values: [Value]) throws {
        _ = try query(sql, values) { _ in () }
    }

    private func scalarInt(_ sql: String, _ values: [Value] = []) throws -> Int64? {
        try query(sql, values) { sqlite3_column_type($0, 0) == SQLITE_NULL ? nil : sqlite3_column_int64($0, 0) }.first ?? nil
    }

    private func scalarText(_ sql: String) throws -> String? {
        try query(sql, []) { sqlite3_column_type($0, 0) == SQLITE_NULL ? nil : Self.text($0, 0) }.first ?? nil
    }

    private static func text(_ s: OpaquePointer, _ i: Int32) -> String {
        sqlite3_column_text(s, i).map { String(cString: $0) } ?? ""
    }

    private static func optText(_ s: OpaquePointer, _ i: Int32) -> String? {
        sqlite3_column_type(s, i) == SQLITE_NULL ? nil : text(s, i)
    }

    private static func ms(_ d: Date) -> Int64 { Int64((d.timeIntervalSince1970 * 1000).rounded()) }
    private static func date(_ ms: Int64) -> Date { Date(timeIntervalSince1970: Double(ms) / 1000) }

    private static func snippet(_ s: OpaquePointer) -> Snippet {
        Snippet(id: UUID(uuidString: text(s, 0)) ?? UUID(), name: text(s, 1), shortcut: text(s, 2), content: text(s, 3),
                description: optText(s, 4), folder: optText(s, 5), trigger: Trigger(rawValue: text(s, 6)) ?? .immediate,
                enabled: sqlite3_column_int64(s, 7) != 0, createdAt: date(sqlite3_column_int64(s, 8)),
                modifiedAt: date(sqlite3_column_int64(s, 9)), revision: Int(sqlite3_column_int64(s, 10)))
    }
}
