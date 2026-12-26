import Darwin
import Foundation
import KeyloomCore
import KeyloomTemplates
import CKeyloomSQLite
import SQLite3

/// Restore treats a backup as untrusted input (security review A-01): the file is opened read-only on a restricted
/// connection, its schema must match the one Keyloom's own migrations produce for its version (no extra triggers,
/// views, indexes or columns), and its rows are copied value by value into a new database built by those migrations,
/// then validated like an import. Only a fully built and validated copy is swapped in.
extension SnippetStore {
    /// Largest backup file accepted (4 × the archive import limit: a database carries indexes, journal and tombstones).
    public static let maxBackupBytes: Int64 = SnippetArchive.maxBytes * 4
    /// Rows per table (snippets including tombstones, sync journal, …) accepted from a backup.
    static let maxBackupRows = 1_000_000
    /// Largest single value read from a backup (SQLITE_LIMIT_LENGTH); a valid snippet body is at most ~320 KB.
    static let maxBackupValueBytes: Int32 = 1 << 20

    /// Checks a backup without changing it: regular file, size, SQLite header, restricted read-only open, schema version
    /// and exact structure, `integrity_check`, row limits.
    public static func validateBackup(at url: URL) throws -> (snippets: Int, folders: Int, schema: Int) {
        let db = try openUntrusted(url)
        defer { sqlite3_close_v2(db) }
        return try inspectUntrusted(db)
    }

    /// Builds a new database from `backup`'s records, keeps the live database as `<name>.before-restore-<timestamp>`
    /// (a hard link: never deleted, never copied over) and atomically renames the new one over `live`. Returns the kept
    /// file. Any failure before the rename leaves `live` untouched and removes the partial copy. The live path never
    /// disappears, so a concurrent opener sees either the old or the restored database. Close other writers first;
    /// a pending rollback journal makes this refuse rather than risk applying it to the new file.
    @discardableResult
    public static func restore(from backup: URL, to live: URL = defaultURL()) throws -> URL {
        try restore(from: backup, to: live, beforeSwap: nil)
    }

    /// `beforeSwap` (tests): runs after the copy is built and validated, right before the swap.
    static func restore(from backup: URL, to live: URL, beforeSwap: ((URL) throws -> Void)?) throws -> URL {
        guard let target = resolved(live), FileManager.default.fileExists(atPath: target.path) else { throw StoreError.notFound(live.path) }
        if FileManager.default.fileExists(atPath: target.path + "-journal") || FileManager.default.fileExists(atPath: target.path + "-wal") {
            throw StoreError.conflict("the live database has a pending journal; close Keyloom and its agent, then try again")
        }
        let source = try openUntrusted(backup)
        defer { sqlite3_close_v2(source) }
        let info = try inspectUntrusted(source)
        let temp = try OwnerOnlyFile.createTemp(near: target)
        func discard() { unlink(temp.path); unlink(temp.path + "-journal") }
        do {
            try buildTrustedCopy(from: source, schema: info.schema, at: temp)
            let store = try SnippetStore(url: temp)
            defer { store.close() }
            try store.validateRestoredRecords()
            store.close()
            try beforeSwap?(temp)
        } catch {
            discard()
            throw error
        }
        let stamp = ISO8601DateFormatter.string(from: Date(), timeZone: .current, formatOptions: [.withYear, .withMonth, .withDay, .withTime])
            .replacingOccurrences(of: ":", with: "")
        var kept = URL(fileURLWithPath: target.path + ".before-restore-\(stamp)")
        var n = 1
        while true {
            if link(target.path, kept.path) == 0 { break }
            guard errno == EEXIST, n < 100 else {
                discard()
                throw StoreError.sqlite(code: SQLITE_CANTOPEN, message: "cannot keep the current database: errno \(errno)")
            }
            n += 1
            kept = URL(fileURLWithPath: target.path + ".before-restore-\(stamp)-\(n)")
        }
        guard rename(temp.path, target.path) == 0 else {
            let e = errno
            discard()
            unlink(kept.path) // only a second name of the unchanged live file
            throw StoreError.sqlite(code: SQLITE_CANTOPEN, message: "cannot install the backup: errno \(e) (the current database is unchanged)")
        }
        return kept
    }

    // MARK: untrusted source

    /// Regular file (no symlink, no FIFO), size limit, SQLite header, then a read-only connection that runs no code
    /// from the file's schema and loads no extensions.
    static func openUntrusted(_ url: URL) throws -> OpaquePointer {
        guard let path = resolved(url)?.path else { throw StoreError.notFound(url.path) }
        let fd = open(path, O_RDONLY | O_NOFOLLOW | O_NONBLOCK)
        guard fd >= 0 else {
            if errno == ENOENT { throw StoreError.notFound(url.path) }
            throw StoreError.invalid("cannot open the backup: errno \(errno)")
        }
        defer { Darwin.close(fd) }
        var st = stat()
        guard fstat(fd, &st) == 0, st.st_mode & S_IFMT == S_IFREG else { throw StoreError.invalid("not a Keyloom backup (not a regular file)") }
        guard Int64(st.st_size) <= maxBackupBytes else { throw StoreError.invalid("the backup is larger than \(maxBackupBytes / 1_000_000) MB") }
        var header = [UInt8](repeating: 0, count: 16)
        guard read(fd, &header, 16) == 16, header == Array("SQLite format 3\0".utf8) else {
            throw StoreError.invalid("not a Keyloom database (not a SQLite file)")
        }
        var db: OpaquePointer?
        guard sqlite3_open_v2(path, &db, SQLITE_OPEN_READONLY | SQLITE_OPEN_NOFOLLOW | SQLITE_OPEN_FULLMUTEX, nil) == SQLITE_OK, let db else {
            defer { sqlite3_close_v2(db) }
            throw StoreError.corrupt(db.map { String(cString: sqlite3_errmsg($0)) } ?? "cannot open backup")
        }
        do { try restrict(db) } catch { sqlite3_close_v2(db); throw error }
        return db
    }

    static func restrict(_ db: OpaquePointer) throws {
        sqlite3_limit(db, SQLITE_LIMIT_LENGTH, maxBackupValueBytes)
        // No extension loading to turn off: the system SQLite is built without it (no sqlite3_enable_load_extension, and
        // SQLITE_DBCONFIG_ENABLE_LOAD_EXTENSION returns SQLITE_MISUSE); `load_extension()` is unavailable to SQL too.
        guard dbConfig(db, SQLITE_DBCONFIG_DEFENSIVE, 1) == 1 else {
            throw StoreError.sqlite(code: SQLITE_ERROR, message: "cannot restrict the backup's SQLite connection")
        }
        guard sqlite3_exec(db, "PRAGMA trusted_schema = OFF; PRAGMA query_only = ON; PRAGMA cell_size_check = ON", nil, nil, nil) == SQLITE_OK else {
            throw StoreError.sqlite(code: sqlite3_errcode(db), message: String(cString: sqlite3_errmsg(db)))
        }
    }

    /// Sets an int `sqlite3_db_config` option and returns the value read back (nil: the call failed). Goes through the
    /// CKeyloomSQLite shim because the function is C-variadic; callers check the read-back value, so it fails closed.
    static func dbConfig(_ db: OpaquePointer, _ op: Int32, _ value: Int32) -> Int32? {
        var state: Int32 = -1
        guard keyloom_sqlite3_db_config_int(db, op, value, &state) == SQLITE_OK else { return nil }
        return state
    }

    /// Schema version, exact structure, integrity and row limits of an untrusted backup; returns its live counts.
    static func inspectUntrusted(_ db: OpaquePointer) throws -> (snippets: Int, folders: Int, schema: Int) {
        let schema = Int(try untrustedInt(db, "PRAGMA user_version"))
        guard schema >= 1 else { throw StoreError.invalid("not a Keyloom database (schema 0)") }
        guard schema <= schemaVersion else { throw StoreError.newerSchema(found: schema, supported: schemaVersion) }
        // Before anything reads table data: a view, trigger or altered table never gets the chance to run or mislead.
        guard try schemaObjects(db) == referenceSchema(version: schema) else {
            throw StoreError.invalid("not a Keyloom backup: its tables, indexes, triggers or views differ from Keyloom's schema v\(schema)")
        }
        var problems: [String] = []
        try untrustedRows(db, "PRAGMA integrity_check(20)") { problems.append(text($0, 0)) }
        guard problems == ["ok"] else { throw StoreError.corrupt(problems.prefix(5).joined(separator: "; ")) }
        var tables: [String] = []
        try untrustedRows(db, "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name") { tables.append(text($0, 0)) }
        for table in tables where try untrustedInt(db, "SELECT count(*) FROM \"\(table)\"") > maxBackupRows {
            throw StoreError.invalid("the backup's \(table) table has more than \(maxBackupRows) rows")
        }
        let snippets = Int(try untrustedInt(db, "SELECT count(*) FROM snippets WHERE deleted = 0"))
        guard snippets <= SnippetArchive.maxSnippets else { throw StoreError.invalid("the backup has more than \(SnippetArchive.maxSnippets) snippets") }
        let folders = schema >= 2
            ? Int(try untrustedInt(db, "SELECT count(*) FROM folders WHERE deleted = 0"))
            : Int(try untrustedInt(db, "SELECT count(DISTINCT lower(trim(folder))) FROM snippets WHERE deleted = 0 AND trim(folder) != ''"))
        return (snippets, folders, schema)
    }

    /// `type|name|table|sql` for every schema object, SQL whitespace-normalised.
    static func schemaObjects(_ db: OpaquePointer) throws -> [String] {
        var out: [String] = []
        try untrustedRows(db, "SELECT type, name, tbl_name, coalesce(sql, '') FROM sqlite_master ORDER BY type, name") { st in
            let sql = text(st, 3).split(whereSeparator: \.isWhitespace).joined(separator: " ")
            out.append([text(st, 0), text(st, 1), text(st, 2), sql].joined(separator: "|"))
        }
        return out
    }

    /// What Keyloom's own migrations create for `version`, built in memory with this SQLite.
    static func referenceSchema(version: Int) throws -> [String] {
        var mem: OpaquePointer?
        defer { sqlite3_close_v2(mem) }
        guard sqlite3_open_v2(":memory:", &mem, SQLITE_OPEN_READWRITE, nil) == SQLITE_OK, let mem else {
            throw StoreError.sqlite(code: SQLITE_CANTOPEN, message: "cannot open an in-memory database")
        }
        for sql in migrations.prefix(version) where sqlite3_exec(mem, sql, nil, nil, nil) != SQLITE_OK {
            throw StoreError.sqlite(code: sqlite3_errcode(mem), message: String(cString: sqlite3_errmsg(mem)))
        }
        return try schemaObjects(mem)
    }

    static func untrustedRows(_ db: OpaquePointer, _ sql: String, _ body: (OpaquePointer) throws -> Void) throws {
        var st: OpaquePointer?
        defer { sqlite3_finalize(st) }
        guard sqlite3_prepare_v2(db, sql, -1, &st, nil) == SQLITE_OK, let st else { throw untrustedError(db) }
        while true {
            let rc = sqlite3_step(st)
            if rc == SQLITE_ROW { try body(st); continue }
            if rc == SQLITE_DONE { return }
            throw untrustedError(db)
        }
    }

    static func untrustedInt(_ db: OpaquePointer, _ sql: String) throws -> Int64 {
        var value: Int64 = 0
        try untrustedRows(db, sql) { value = sqlite3_column_int64($0, 0) }
        return value
    }

    static func untrustedError(_ db: OpaquePointer) -> StoreError {
        let rc = sqlite3_errcode(db) & 0xFF, m = String(cString: sqlite3_errmsg(db))
        if rc == SQLITE_CORRUPT || rc == SQLITE_NOTADB { return .corrupt(m) }
        if rc == SQLITE_TOOBIG { return .invalid("the backup holds a value larger than \(maxBackupValueBytes / 1024) KB") }
        return .invalid("not a usable Keyloom backup: \(m)")
    }

    // MARK: trusted copy

    /// Creates the backup's schema version with Keyloom's migrations in `temp`, copies every table's rows value by value
    /// (sync triggers silenced, as when applying remote changes), migrates to the current schema, erases tombstone
    /// contents and gives the copy a fresh sync identity. One transaction: nothing half-built is ever committed.
    static func buildTrustedCopy(from source: OpaquePointer, schema: Int, at temp: URL) throws {
        var dest: OpaquePointer?
        defer { sqlite3_close_v2(dest) }
        guard sqlite3_open_v2(temp.path, &dest, SQLITE_OPEN_READWRITE | SQLITE_OPEN_NOFOLLOW | SQLITE_OPEN_FULLMUTEX, nil) == SQLITE_OK, let dest else {
            throw StoreError.sqlite(code: SQLITE_CANTOPEN, message: dest.map { String(cString: sqlite3_errmsg($0)) } ?? "cannot create the new database")
        }
        func exec(_ sql: String) throws {
            guard sqlite3_exec(dest, sql, nil, nil, nil) == SQLITE_OK else {
                throw StoreError.invalid("backup rejected: \(String(cString: sqlite3_errmsg(dest)))")
            }
        }
        try exec("PRAGMA journal_mode = DELETE; PRAGMA secure_delete = ON; BEGIN IMMEDIATE")
        for sql in migrations.prefix(schema) { try exec(sql) }
        if schema >= 3 { try exec("INSERT INTO meta (key, value) VALUES ('sync_applying', '1')") }
        var tables: [String] = []
        try untrustedRows(dest, "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name") { tables.append(text($0, 0)) }
        for table in tables { try copyRows(of: table, from: source, to: dest) }
        if schema >= 3 { try exec("INSERT OR REPLACE INTO meta (key, value) VALUES ('sync_applying', '1')") } // the copied meta may lack it
        for sql in migrations.dropFirst(schema) { try exec(sql) }
        try exec("""
            PRAGMA user_version = \(migrations.count);
            UPDATE snippets SET name = '', content = '', description = NULL, folder = NULL, folder_id = NULL WHERE deleted = 1;
            UPDATE variables SET value = '' WHERE deleted = 1;
            DELETE FROM meta WHERE key = 'sync_applying';
            INSERT OR REPLACE INTO meta (key, value) VALUES ('device_id', lower(hex(randomblob(16))));
            COMMIT
            """)
    }

    /// Fixed column lists from the trusted schema; values are bound, never interpolated. STRICT tables reject wrong types.
    static func copyRows(of table: String, from source: OpaquePointer, to dest: OpaquePointer) throws {
        var columns: [String] = []
        try untrustedRows(dest, "PRAGMA table_info(\"\(table)\")") { columns.append("\"\(text($0, 1))\"") }
        let list = columns.joined(separator: ", ")
        let marks = Array(repeating: "?", count: columns.count).joined(separator: ", ")
        var insert: OpaquePointer?
        defer { sqlite3_finalize(insert) }
        guard sqlite3_prepare_v2(dest, "INSERT OR REPLACE INTO \"\(table)\" (\(list)) VALUES (\(marks))", -1, &insert, nil) == SQLITE_OK, let insert else {
            throw StoreError.sqlite(code: sqlite3_errcode(dest), message: String(cString: sqlite3_errmsg(dest)))
        }
        var count = 0
        try untrustedRows(source, "SELECT \(list) FROM \"\(table)\"") { row in
            count += 1
            guard count <= maxBackupRows else { throw StoreError.invalid("the backup's \(table) table has more than \(maxBackupRows) rows") }
            for i in 0..<Int32(columns.count) { sqlite3_bind_value(insert, i + 1, sqlite3_column_value(row, i)) }
            defer { sqlite3_reset(insert); sqlite3_clear_bindings(insert) }
            guard sqlite3_step(insert) == SQLITE_DONE else {
                throw StoreError.invalid("backup rejected (\(table)): \(String(cString: sqlite3_errmsg(dest)))")
            }
        }
    }

    /// The same rules an import or a sync apply enforces, on every live record of a freshly built copy.
    func validateRestoredRecords() throws {
        func reject(_ m: String) -> StoreError { .invalid("backup rejected: \(m)") }
        for table in ["snippets", "folders"] {
            for id in try query("SELECT id FROM \(table)", [], row: { Self.text($0, 0) }) where UUID(uuidString: id)?.uuidString != id {
                throw reject("invalid \(table) id “\(id.prefix(40))”")
            }
        }
        for s in try all() {
            do { try validate(s) } catch let e as StoreError { throw reject("\(e)") }
        }
        for f in try folders() { if let p = SnippetRules.folderNameProblem(f.name) { throw reject(p) } }
        let variables = try variableEntries()
        guard variables.count <= SnippetArchive.maxVariables else { throw reject("more than \(SnippetArchive.maxVariables) variables") }
        for v in variables { try Self.checkVariable(v.name, v.value) }
        for c in try counters() where !TemplateNames.isValid(c.name) { throw reject("invalid counter name “\(c.name.prefix(40))”") }
        for app in try excludedApps() {
            if let p = Self.bundleIDProblem(app.bundleID) ?? (app.name.count > SnippetRules.maxNameLength ? "app name too long" : nil) { throw reject(p) }
        }
        for p in try peers() where !Self.isValidDeviceID(p.deviceID) { throw reject("invalid sync device id") }
    }
}
