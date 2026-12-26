import Foundation
import KeyloomCore
import KeyloomTemplates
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

    /// Another process holds the maintenance lock, or SQLite is busy or locked: the same file can open fine moments
    /// later, so a reader must not remember it as "already tried" (the agent's reload stamp).
    public var isTransient: Bool {
        switch self {
        case .conflict(let m): return m == DatabaseMaintenanceLock.busyMessage
        case .sqlite(let c, _): return c & 0xFF == SQLITE_BUSY || c & 0xFF == SQLITE_LOCKED
        default: return false
        }
    }
}

/// One SQLite connection. Not thread-safe: use from one thread, open per task, close when done
/// (the agent opens one per reload; the CLI one per command).
public final class SnippetStore {
    public static var schemaVersion: Int { migrations.count }
    public let url: URL
    var db: OpaquePointer?
    var statements: [String: OpaquePointer] = [:]
    public private(set) var deviceID = ""

    /// `KEYLOOM_DB` overrides the location (tests, benchmark datasets). A test-isolation marker (TestIsolation) takes
    /// precedence and fails closed: an invalid marker yields a path that can't be opened, never the real database.
    public static func defaultURL() -> URL {
        switch TestIsolation.resolve() {
        case .success(let test?): return test
        case .failure: return URL(fileURLWithPath: "/dev/null/keyloom-test-isolation-refused.sqlite3")
        case .success(nil): break
        }
        if let p = ProcessInfo.processInfo.environment["KEYLOOM_DB"], !p.isEmpty { return URL(fileURLWithPath: p) }
        return FileManager.default.homeDirectoryForCurrentUser
            .appendingPathComponent("Library/Application Support/Keyloom/keyloom.sqlite3")
    }

    /// How a store opens its file.
    /// - `readWrite`: creates the file if needed and migrates it in place. Before upgrading an older schema it keeps a
    ///   copy of the original as `<name>.before-v<N>-<timestamp>` (N = the schema it is upgraded to; 0600; never deleted).
    /// - `readOnly`: never creates, migrates, chmods or writes the file (SQLITE_OPEN_READONLY). Reads come from a
    ///   consistent in-memory snapshot, migrated in memory when the file has an older schema, so every read API works on
    ///   v1/v2 files; writes fail (`query_only`). A missing file is `.notFound("no database yet …")`; a newer schema is refused.
    /// - `scratchCopy`: like `readOnly`, but the snapshot accepts writes, which are discarded on close (dry runs).
    public enum OpenMode: Sendable { case readWrite, readOnly, scratchCopy }

    public let mode: OpenMode
    /// The schema of the file on disk (for `readOnly`/`scratchCopy` it can be older than `currentSchemaVersion()`).
    public private(set) var fileSchemaVersion = 0
    /// The copy kept before this open migrated the file (readWrite only), if it did.
    public private(set) var keptBeforeMigration: URL?
    /// Read-only connection to the file when `db` is an in-memory snapshot; `backup` copies from it.
    var fileDB: OpaquePointer?

    /// Opens (creating if needed), checks integrity and migrates. `busyTimeoutMs` bounds waits for another writer
    /// (the agent uses a short one for counter reservations so an expansion never waits long).
    /// The shared maintenance lock this read-write connection holds for its lifetime (DatabaseMaintenanceLock).
    private var maintenanceAccess: DatabaseMaintenanceLock?

    /// `coordinated` = false only for owners that revalidate an idle connection under their own per-access lock
    /// (SnippetLibrary); every other read-write connection holds the shared maintenance lock until `close()`.
    public init(url: URL = SnippetStore.defaultURL(), mode: OpenMode = .readWrite, checkIntegrity: Bool = true,
                busyTimeoutMs: Int = 5000, coordinated: Bool = true) throws {
        self.mode = mode
        if mode != .readWrite {
            let real = Self.resolved(url)
            let exists = real.map { FileManager.default.fileExists(atPath: $0.path) } ?? false
            // A dry run against no database checks against an empty one; nothing is created on disk.
            guard exists || mode == .scratchCopy else {
                throw StoreError.notFound("no database yet at \(url.path) (it is created by the first change)")
            }
            self.url = exists ? real! : url
            do { try openSnapshot(fromFile: exists, checkIntegrity: checkIntegrity, busyTimeoutMs: busyTimeoutMs) } catch { close(); throw error }
            return
        }
        let requestedDir = url.deletingLastPathComponent()
        try FileManager.default.createDirectory(at: requestedDir, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        guard let url = Self.resolved(url) else { throw StoreError.sqlite(code: SQLITE_CANTOPEN, message: "cannot resolve \(requestedDir.path)") }
        self.url = url
        if coordinated {
            // Before the file is created or opened: a replacement in progress elsewhere refuses the connection.
            guard let access = try DatabaseMaintenanceLock.tryAcquire(forDatabase: url, .shared) else {
                throw StoreError.conflict(DatabaseMaintenanceLock.busyMessage)
            }
            maintenanceAccess = access
        }
        do {
            // Owner-only from the first byte: private directory, file created 0600 without following symlinks.
            try OwnerOnlyFile.ensurePrivateDirectory(url.deletingLastPathComponent())
            try OwnerOnlyFile.createIfNeeded(url)
        } catch let e as OwnerOnlyFile.Failure {
            throw StoreError.sqlite(code: SQLITE_CANTOPEN, message: e.description)
        }
        let flags = SQLITE_OPEN_READWRITE | SQLITE_OPEN_CREATE | SQLITE_OPEN_NOFOLLOW | SQLITE_OPEN_FULLMUTEX
        let rc = sqlite3_open_v2(url.path, &db, flags, nil)
        guard rc == SQLITE_OK else {
            let msg = db.map { String(cString: sqlite3_errmsg($0)) } ?? "open failed"
            sqlite3_close(db); db = nil
            throw StoreError.sqlite(code: rc, message: msg)
        }
        do {
            // SQLite creates its journal with the database file's permissions (0600, see above).
            try exec("PRAGMA busy_timeout = \(max(0, busyTimeoutMs))")
            // Overwrite deleted content on disk, so deleted snippets don't linger in free pages.
            try exec("PRAGMA secure_delete = ON")
            try exec("PRAGMA journal_mode = DELETE") // see docs/development/architecture.md ADR-4: WAL brings no benefit for this access pattern
            if checkIntegrity { try quickCheck() }
            fileSchemaVersion = try currentSchemaVersion()
            if fileSchemaVersion >= 1 && fileSchemaVersion < Self.schemaVersion { keptBeforeMigration = try keepBeforeMigration() }
            try migrate()
            fileSchemaVersion = try currentSchemaVersion()
            // A marker can only exist inside an apply transaction; one left by a bug must never silence the journal.
            if try currentSchemaVersion() >= 3, try scalarInt("SELECT 1 FROM meta WHERE key = 'sync_applying'") != nil {
                try exec("DELETE FROM meta WHERE key = 'sync_applying'")
            }
            deviceID = try scalarText("SELECT value FROM meta WHERE key = 'device_id'") ?? ""
            try seedDefaultExclusionsIfNeeded()
        } catch {
            close()
            throw error
        }
    }

    /// readOnly/scratchCopy: opens the file read-only, checks it, and snapshots it into memory (migrated there if older).
    private func openSnapshot(fromFile: Bool, checkIntegrity: Bool, busyTimeoutMs: Int) throws {
        guard fromFile else {
            guard sqlite3_open_v2(":memory:", &db, SQLITE_OPEN_READWRITE | SQLITE_OPEN_FULLMUTEX, nil) == SQLITE_OK else {
                throw StoreError.sqlite(code: SQLITE_CANTOPEN, message: "cannot open an in-memory database")
            }
            try migrate()
            deviceID = try scalarText("SELECT value FROM meta WHERE key = 'device_id'") ?? ""
            return
        }
        let rc = sqlite3_open_v2(url.path, &fileDB, SQLITE_OPEN_READONLY | SQLITE_OPEN_NOFOLLOW | SQLITE_OPEN_FULLMUTEX, nil)
        guard rc == SQLITE_OK else {
            throw StoreError.sqlite(code: rc, message: fileDB.map { String(cString: sqlite3_errmsg($0)) } ?? "open failed")
        }
        sqlite3_busy_timeout(fileDB, Int32(clamping: max(0, busyTimeoutMs)))
        db = fileDB // checks run on the file connection
        defer { if db == fileDB { db = nil } }
        if checkIntegrity { try quickCheck() }
        fileSchemaVersion = try currentSchemaVersion()
        for s in statements.values { sqlite3_finalize(s) }
        statements.removeAll()
        if fileSchemaVersion > Self.schemaVersion { throw StoreError.newerSchema(found: fileSchemaVersion, supported: Self.schemaVersion) }
        var mem: OpaquePointer?
        guard sqlite3_open_v2(":memory:", &mem, SQLITE_OPEN_READWRITE | SQLITE_OPEN_FULLMUTEX, nil) == SQLITE_OK,
              let backup = sqlite3_backup_init(mem, "main", fileDB, "main") else {
            defer { sqlite3_close(mem) }
            throw StoreError.sqlite(code: sqlite3_errcode(mem), message: mem.map { String(cString: sqlite3_errmsg($0)) } ?? "snapshot failed")
        }
        let step = sqlite3_backup_step(backup, -1), finish = sqlite3_backup_finish(backup)
        db = mem
        guard step == SQLITE_DONE, finish == SQLITE_OK else { throw mapError(step == SQLITE_DONE ? finish : step, String(cString: sqlite3_errmsg(mem))) }
        try migrate() // in memory only
        if mode == .readOnly { try exec("PRAGMA query_only = ON") }
        deviceID = try scalarText("SELECT value FROM meta WHERE key = 'device_id'") ?? ""
    }

    /// Keeps the pre-migration file as `<name>.before-v<N>-<timestamp>` (a 0600 consistent copy; never deleted).
    private func keepBeforeMigration() throws -> URL {
        let stamp = ISO8601DateFormatter.string(from: Date(), timeZone: .current, formatOptions: [.withYear, .withMonth, .withDay, .withTime])
            .replacingOccurrences(of: ":", with: "")
        let base = url.path + ".before-v\(Self.schemaVersion)-\(stamp)"
        var n = 1
        while true {
            let kept = URL(fileURLWithPath: n == 1 ? base : "\(base)-\(n)")
            if !FileManager.default.fileExists(atPath: kept.path) {
                do {
                    try writeBackup(to: kept, includeSensitiveVariables: true, replacingExisting: false)
                    return kept
                } catch StoreError.conflict where FileManager.default.fileExists(atPath: kept.path) {
                    // Another process opening the same old database took this name between the check and the link.
                }
            }
            n += 1
        }
    }

    deinit { close() }

    /// NOFOLLOW refuses a symlinked database file, so directory symlinks (e.g. /var → /private/var) are resolved first.
    /// realpath, not resolvingSymlinksInPath: Foundation re-strips /private, reintroducing the symlink.
    /// Identity, size and change times of the database file: one `lstat`, no open. Every committed write changes
    /// mtime (and repair replaces the inode), so equal stamps mean nothing to re-read.
    public struct FileStamp: Equatable, Sendable {
        let device, inode, size, mtimeNs, ctimeNs: Int64

        /// Same file (device and inode): false after restore or repair renamed a new file over the path, or a deletion.
        public func isSameFile(as other: FileStamp?) -> Bool { other.map { device == $0.device && inode == $0.inode } ?? false }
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
        if let db, db != fileDB { sqlite3_close_v2(db) }
        if let fileDB { sqlite3_close_v2(fileDB) }
        db = nil; fileDB = nil
        maintenanceAccess = nil // after the connection is closed
    }

    // MARK: schema

    static let migrations: [String] = [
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
        // v2: folder entities (empty folders, stable ids, one-row renames), templates, counters, variables.
        // Existing folder names become folders (case-insensitively merged); snippet data is otherwise untouched.
        """
        CREATE TABLE folders (
          id TEXT PRIMARY KEY NOT NULL,
          name TEXT NOT NULL,
          created_at INTEGER NOT NULL,
          modified_at INTEGER NOT NULL,
          revision INTEGER NOT NULL DEFAULT 1,
          device_id TEXT NOT NULL,
          deleted INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0,1))
        ) STRICT;
        CREATE UNIQUE INDEX folders_live_name ON folders(name COLLATE NOCASE) WHERE deleted = 0;
        INSERT INTO folders (id, name, created_at, modified_at, revision, device_id)
          SELECT upper(hex(randomblob(4)) || '-' || hex(randomblob(2)) || '-' || hex(randomblob(2)) || '-' ||
                       hex(randomblob(2)) || '-' || hex(randomblob(6))),
                 min(trim(folder)), CAST(unixepoch('subsec') * 1000 AS INTEGER), CAST(unixepoch('subsec') * 1000 AS INTEGER), 1,
                 (SELECT value FROM meta WHERE key = 'device_id')
          FROM snippets WHERE deleted = 0 AND folder IS NOT NULL AND trim(folder) != ''
          GROUP BY trim(folder) COLLATE NOCASE;
        ALTER TABLE snippets ADD COLUMN folder_id TEXT;
        ALTER TABLE snippets ADD COLUMN is_template INTEGER NOT NULL DEFAULT 0 CHECK (is_template IN (0,1));
        UPDATE snippets SET folder_id = (SELECT f.id FROM folders f WHERE f.name = trim(snippets.folder) COLLATE NOCASE)
          WHERE deleted = 0 AND folder IS NOT NULL AND trim(folder) != '';
        UPDATE snippets SET folder = NULL;
        DROP INDEX snippets_live_folder;
        CREATE INDEX snippets_live_folder_id ON snippets(folder_id) WHERE deleted = 0;
        CREATE TABLE counters (name TEXT PRIMARY KEY NOT NULL, value INTEGER NOT NULL, modified_at INTEGER NOT NULL) STRICT;
        CREATE TABLE variables (name TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL, modified_at INTEGER NOT NULL) STRICT;
        """,
        // v3: app exclusions, variable flags + revisions/tombstones (sync), and the sync journal and bookkeeping.
        // `sync_log` is written only by triggers, which stay silent while a `meta.sync_applying` row exists (set inside
        // the transaction that applies a remote change, so remote changes never echo back). Sensitive variables are
        // never journaled, even when marked synced (security review S-18). Existing rows are seeded
        // into the log (folders first) so the first sync sends everything. Counters are device-local and never logged.
        """
        CREATE TABLE excluded_apps (bundle_id TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL, added_at INTEGER NOT NULL) STRICT;
        ALTER TABLE variables ADD COLUMN synced INTEGER NOT NULL DEFAULT 0 CHECK (synced IN (0,1));
        ALTER TABLE variables ADD COLUMN sensitive INTEGER NOT NULL DEFAULT 0 CHECK (sensitive IN (0,1));
        ALTER TABLE variables ADD COLUMN revision INTEGER NOT NULL DEFAULT 1;
        ALTER TABLE variables ADD COLUMN device_id TEXT NOT NULL DEFAULT '';
        ALTER TABLE variables ADD COLUMN deleted INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0,1));
        UPDATE variables SET device_id = (SELECT value FROM meta WHERE key = 'device_id');
        CREATE TABLE sync_log (seq INTEGER PRIMARY KEY AUTOINCREMENT, kind TEXT NOT NULL, record_id TEXT NOT NULL,
          revision INTEGER NOT NULL, at INTEGER NOT NULL) STRICT;
        CREATE TABLE sync_state (kind TEXT NOT NULL, record_id TEXT NOT NULL, synced_revision INTEGER NOT NULL, synced_hash TEXT NOT NULL,
          PRIMARY KEY (kind, record_id)) STRICT;
        CREATE TABLE sync_peers (device_id TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL, last_sequence INTEGER NOT NULL DEFAULT 0,
          last_seen INTEGER, removed INTEGER NOT NULL DEFAULT 0 CHECK (removed IN (0,1))) STRICT;
        CREATE TABLE sync_conflicts (id TEXT PRIMARY KEY NOT NULL, kind TEXT NOT NULL, record_id TEXT NOT NULL, local_json TEXT,
          remote_json TEXT, remote_revision INTEGER NOT NULL, remote_hash TEXT NOT NULL, detected_at INTEGER NOT NULL,
          resolved INTEGER NOT NULL DEFAULT 0 CHECK (resolved IN (0,1))) STRICT;
        CREATE INDEX sync_conflicts_record ON sync_conflicts(kind, record_id);
        CREATE TRIGGER snippets_sync_insert AFTER INSERT ON snippets
          WHEN NOT EXISTS (SELECT 1 FROM meta WHERE key = 'sync_applying')
          BEGIN INSERT INTO sync_log (kind, record_id, revision, at)
            VALUES ('snippet', NEW.id, NEW.revision, CAST(unixepoch('subsec') * 1000 AS INTEGER)); END;
        CREATE TRIGGER snippets_sync_update AFTER UPDATE ON snippets
          WHEN NEW.revision IS NOT OLD.revision AND NOT EXISTS (SELECT 1 FROM meta WHERE key = 'sync_applying')
          BEGIN INSERT INTO sync_log (kind, record_id, revision, at)
            VALUES ('snippet', NEW.id, NEW.revision, CAST(unixepoch('subsec') * 1000 AS INTEGER)); END;
        CREATE TRIGGER folders_sync_insert AFTER INSERT ON folders
          WHEN NOT EXISTS (SELECT 1 FROM meta WHERE key = 'sync_applying')
          BEGIN INSERT INTO sync_log (kind, record_id, revision, at)
            VALUES ('folder', NEW.id, NEW.revision, CAST(unixepoch('subsec') * 1000 AS INTEGER)); END;
        CREATE TRIGGER folders_sync_update AFTER UPDATE ON folders
          WHEN NEW.revision IS NOT OLD.revision AND NOT EXISTS (SELECT 1 FROM meta WHERE key = 'sync_applying')
          BEGIN INSERT INTO sync_log (kind, record_id, revision, at)
            VALUES ('folder', NEW.id, NEW.revision, CAST(unixepoch('subsec') * 1000 AS INTEGER)); END;
        CREATE TRIGGER variables_sync_insert AFTER INSERT ON variables
          WHEN NEW.synced = 1 AND NEW.sensitive = 0 AND NOT EXISTS (SELECT 1 FROM meta WHERE key = 'sync_applying')
          BEGIN INSERT INTO sync_log (kind, record_id, revision, at)
            VALUES ('variable', NEW.name, NEW.revision, CAST(unixepoch('subsec') * 1000 AS INTEGER)); END;
        CREATE TRIGGER variables_sync_update AFTER UPDATE ON variables
          WHEN NEW.synced = 1 AND NEW.sensitive = 0 AND (NEW.revision IS NOT OLD.revision OR OLD.synced = 0 OR OLD.sensitive = 1)
            AND NOT EXISTS (SELECT 1 FROM meta WHERE key = 'sync_applying')
          BEGIN INSERT INTO sync_log (kind, record_id, revision, at)
            VALUES ('variable', NEW.name, NEW.revision, CAST(unixepoch('subsec') * 1000 AS INTEGER)); END;
        CREATE TRIGGER snippets_erase_conflicts AFTER UPDATE OF deleted ON snippets WHEN NEW.deleted = 1
          BEGIN UPDATE sync_conflicts SET local_json = NULL, remote_json = NULL, resolved = 1 WHERE kind = 'snippet' AND record_id = NEW.id; END;
        CREATE TRIGGER folders_erase_conflicts AFTER UPDATE OF deleted ON folders WHEN NEW.deleted = 1
          BEGIN UPDATE sync_conflicts SET local_json = NULL, remote_json = NULL, resolved = 1 WHERE kind = 'folder' AND record_id = NEW.id; END;
        CREATE TRIGGER variables_erase_conflicts AFTER UPDATE OF deleted ON variables WHEN NEW.deleted = 1
          BEGIN UPDATE sync_conflicts SET local_json = NULL, remote_json = NULL, resolved = 1 WHERE kind = 'variable' AND record_id = NEW.name; END;
        CREATE TRIGGER variables_erase_conflicts_on_delete AFTER DELETE ON variables
          BEGIN UPDATE sync_conflicts SET local_json = NULL, remote_json = NULL, resolved = 1 WHERE kind = 'variable' AND record_id = OLD.name; END;
        INSERT INTO sync_log (kind, record_id, revision, at)
          SELECT 'folder', id, revision, CAST(unixepoch('subsec') * 1000 AS INTEGER) FROM folders ORDER BY rowid;
        INSERT INTO sync_log (kind, record_id, revision, at)
          SELECT 'snippet', id, revision, CAST(unixepoch('subsec') * 1000 AS INTEGER) FROM snippets ORDER BY rowid;
        """,
    ]

    public func currentSchemaVersion() throws -> Int { Int(try scalarInt("PRAGMA user_version") ?? 0) }

    func migrate() throws {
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

    /// Snippet columns with the folder name joined in (live folders only). Use with `FROM \(Self.source)`.
    static let columns = """
        s.id, s.name, s.shortcut, s.content, s.description, f.name, s.trigger, s.enabled, s.created_at, s.modified_at, s.revision,
        s.folder_id, s.is_template
        """
    static let source = "snippets s LEFT JOIN folders f ON f.id = s.folder_id AND f.deleted = 0"

    /// Live snippets ordered by shortcut, optionally only those in the folder with this name (case-insensitive).
    public func all(folder: String? = nil) throws -> [Snippet] {
        if let folder {
            return try query("SELECT \(Self.columns) FROM \(Self.source) WHERE s.deleted = 0 AND f.name = ? COLLATE NOCASE ORDER BY s.shortcut",
                             [.text(folder)], row: Self.snippet)
        }
        return try query("SELECT \(Self.columns) FROM \(Self.source) WHERE s.deleted = 0 ORDER BY s.shortcut", [], row: Self.snippet)
    }

    /// By full UUID or by exact shortcut.
    public func find(_ ref: String) throws -> Snippet? {
        if let id = UUID(uuidString: ref) {
            return try query("SELECT \(Self.columns) FROM \(Self.source) WHERE s.deleted = 0 AND s.id = ?", [.text(id.uuidString)], row: Self.snippet).first
        }
        return try query("SELECT \(Self.columns) FROM \(Self.source) WHERE s.deleted = 0 AND s.shortcut = ?", [.text(ref)], row: Self.snippet).first
    }

    /// Case-insensitive substring search over name, shortcut, content, description and folder.
    public func search(_ text: String) throws -> [Snippet] {
        let escaped = text.replacingOccurrences(of: "\\", with: "\\\\").replacingOccurrences(of: "%", with: "\\%")
            .replacingOccurrences(of: "_", with: "\\_")
        let p = Value.text("%\(escaped)%")
        return try query("""
            SELECT \(Self.columns) FROM \(Self.source) WHERE s.deleted = 0 AND (
              s.name LIKE ?1 ESCAPE '\\' OR s.shortcut LIKE ?1 ESCAPE '\\' OR s.content LIKE ?1 ESCAPE '\\'
              OR s.description LIKE ?1 ESCAPE '\\' OR f.name LIKE ?1 ESCAPE '\\')
            ORDER BY s.shortcut
            """, [p], row: Self.snippet)
    }

    /// What the agent needs: enabled live snippets, minimal columns.
    public func indexEntries() throws -> [ShortcutIndex.Entry] {
        try query("SELECT shortcut, content, trigger, is_template FROM snippets WHERE deleted = 0 AND enabled = 1", []) { s in
            ShortcutIndex.Entry(shortcut: Self.text(s, 0), expansion: Self.text(s, 1), trigger: Trigger(rawValue: Self.text(s, 2)) ?? .immediate,
                                isTemplate: sqlite3_column_int64(s, 3) != 0)
        }
    }

    /// Bodies of live snippets (enabled or not) by shortcut, for `{snippet:…}` references in templates.
    public func snippetBodies(_ shortcuts: Set<String>) throws -> [String: (content: String, isTemplate: Bool)] {
        var out: [String: (content: String, isTemplate: Bool)] = [:]
        for shortcut in shortcuts {
            let rows = try query("SELECT content, is_template FROM snippets WHERE deleted = 0 AND shortcut = ?", [.text(shortcut)]) {
                (content: Self.text($0, 0), isTemplate: sqlite3_column_int64($0, 1) != 0)
            }
            if let row = rows.first { out[shortcut] = row }
        }
        return out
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
            let folder = try resolveFolder(for: s)
            out.folderID = folder?.id
            out.folder = folder?.name
            try run("""
                UPDATE snippets SET name = ?, shortcut = ?, content = ?, description = ?, folder_id = ?, is_template = ?, trigger = ?,
                  enabled = ?, modified_at = ?, revision = ?, device_id = ? WHERE id = ? AND revision = ? AND deleted = 0
                """, [.text(out.name), .text(out.shortcut), .text(out.content), .optText(out.description), .optText(folder?.id.uuidString),
                      .int(out.isTemplate ? 1 : 0), .text(out.trigger.rawValue), .int(out.enabled ? 1 : 0), .int(Self.ms(out.modifiedAt)),
                      .int(Int64(out.revision)), .text(deviceID), .text(s.id.uuidString), .int(Int64(s.revision))])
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
                UPDATE snippets SET deleted = 1, name = '', content = '', description = NULL, folder = NULL, folder_id = NULL,
                  revision = revision + 1, modified_at = ?, device_id = ? WHERE id = ? AND deleted = 0
                """, [.int(Self.ms(Date())), .text(deviceID), .text(id.uuidString)])
            if sqlite3_changes(db) == 0 { throw StoreError.notFound(id.uuidString) }
        }
    }

    // MARK: folders

    public func folders() throws -> [Folder] {
        try query("SELECT id, name, created_at, modified_at, revision FROM folders WHERE deleted = 0 ORDER BY name COLLATE NOCASE", []) {
            Folder(id: UUID(uuidString: Self.text($0, 0)) ?? UUID(), name: Self.text($0, 1), createdAt: Self.date(sqlite3_column_int64($0, 2)),
                   modifiedAt: Self.date(sqlite3_column_int64($0, 3)), revision: Int(sqlite3_column_int64($0, 4)))
        }
    }

    /// Creates a folder; a live folder with the same name (case-insensitive) is a conflict.
    @discardableResult
    public func createFolder(_ name: String) throws -> Folder {
        try transaction { try createFolderLocked(name) }
    }

    public func renameFolder(id: UUID, to name: String) throws {
        let trimmed = name.trimmingCharacters(in: .whitespacesAndNewlines)
        if let p = SnippetRules.folderNameProblem(trimmed) { throw StoreError.invalid(p) }
        try transaction {
            if let other = try scalarText("SELECT id FROM folders WHERE deleted = 0 AND name = ? COLLATE NOCASE AND id != ?",
                                          [.text(trimmed), .text(id.uuidString)]), !other.isEmpty {
                throw StoreError.conflict("a folder named “\(trimmed)” already exists")
            }
            try run("UPDATE folders SET name = ?, modified_at = ?, revision = revision + 1, device_id = ? WHERE id = ? AND deleted = 0",
                    [.text(trimmed), .int(Self.ms(Date())), .text(deviceID), .text(id.uuidString)])
            if sqlite3_changes(db) == 0 { throw StoreError.notFound("folder \(id.uuidString)") }
        }
    }

    /// Deletes the folder (tombstone). Its snippets are kept and become unfiled (each counts as an edit).
    public func deleteFolder(id: UUID) throws {
        try transaction {
            try run("""
                UPDATE snippets SET folder_id = NULL, revision = revision + 1, modified_at = ?, device_id = ?
                WHERE deleted = 0 AND folder_id = ?
                """, [.int(Self.ms(Date())), .text(deviceID), .text(id.uuidString)])
            try run("UPDATE folders SET deleted = 1, modified_at = ?, revision = revision + 1, device_id = ? WHERE id = ? AND deleted = 0",
                    [.int(Self.ms(Date())), .text(deviceID), .text(id.uuidString)])
            if sqlite3_changes(db) == 0 { throw StoreError.notFound("folder \(id.uuidString)") }
        }
    }

    /// Moves snippets into a folder (nil: unfiled), in one transaction.
    public func moveSnippets(_ ids: [UUID], toFolder folderID: UUID?) throws {
        try transaction {
            if let folderID, try scalarInt("SELECT 1 FROM folders WHERE deleted = 0 AND id = ?", [.text(folderID.uuidString)]) == nil {
                throw StoreError.notFound("folder \(folderID.uuidString)")
            }
            for id in ids {
                try run("""
                    UPDATE snippets SET folder_id = ?, revision = revision + 1, modified_at = ?, device_id = ?
                    WHERE deleted = 0 AND id = ? AND folder_id IS NOT ?
                    """, [.optText(folderID?.uuidString), .int(Self.ms(Date())), .text(deviceID), .text(id.uuidString),
                          .optText(folderID?.uuidString)])
            }
        }
    }

    func createFolderLocked(_ name: String) throws -> Folder {
        let trimmed = name.trimmingCharacters(in: .whitespacesAndNewlines)
        if let p = SnippetRules.folderNameProblem(trimmed) { throw StoreError.invalid(p) }
        if try scalarInt("SELECT 1 FROM folders WHERE deleted = 0 AND name = ? COLLATE NOCASE", [.text(trimmed)]) != nil {
            throw StoreError.conflict("a folder named “\(trimmed)” already exists")
        }
        let folder = Folder(name: trimmed)
        try run("INSERT INTO folders (id, name, created_at, modified_at, revision, device_id) VALUES (?, ?, ?, ?, 1, ?)",
                [.text(folder.id.uuidString), .text(trimmed), .int(Self.ms(folder.createdAt)), .int(Self.ms(folder.modifiedAt)), .text(deviceID)])
        return folder
    }

    /// The folder a write should use: `folderID` if set (must exist), else find-or-create by `folder` name, else none.
    func resolveFolder(for s: Snippet) throws -> (id: UUID, name: String)? {
        if let id = s.folderID {
            guard let name = try scalarText("SELECT name FROM folders WHERE deleted = 0 AND id = ?", [.text(id.uuidString)]) else {
                throw StoreError.conflict("the snippet's folder no longer exists")
            }
            return (id, name)
        }
        guard let name = s.folder?.trimmingCharacters(in: .whitespacesAndNewlines), !name.isEmpty else { return nil }
        if let row = try query("SELECT id, name FROM folders WHERE deleted = 0 AND name = ? COLLATE NOCASE", [.text(name)], row: {
            (UUID(uuidString: Self.text($0, 0)) ?? UUID(), Self.text($0, 1))
        }).first { return row }
        let created = try createFolderLocked(name)
        return (created.id, created.name)
    }

    // MARK: template counters and variables

    /// Increments a counter and returns its new value (first use: 1). Must run inside `beginTransaction()`…`commit()`,
    /// so the reservation is undone if the expansion fails before committing.
    public func reserveCounter(_ name: String) throws -> Int {
        precondition(inTransaction, "reserveCounter needs an open transaction")
        guard TemplateNames.isValid(name) else { throw StoreError.invalid("invalid counter name “\(name)”") }
        let value = try scalarInt("""
            INSERT INTO counters (name, value, modified_at) VALUES (?, 1, ?)
            ON CONFLICT(name) DO UPDATE SET value = value + 1, modified_at = excluded.modified_at
            RETURNING value
            """, [.text(name), .int(Self.ms(Date()))])
        return Int(value ?? 1)
    }

    /// Current value (0 if never used), for previews: reading never changes a counter.
    public func counterValue(_ name: String) throws -> Int {
        Int(try scalarInt("SELECT value FROM counters WHERE name = ?", [.text(name)]) ?? 0)
    }

    public func counters() throws -> [(name: String, value: Int)] {
        try query("SELECT name, value FROM counters ORDER BY name", []) { (Self.text($0, 0), Int(sqlite3_column_int64($0, 1))) }
    }

    /// Sets the value the next use continues from (the next expansion inserts value + 1). Deleting = never used.
    public func setCounter(_ name: String, to value: Int?) throws {
        guard TemplateNames.isValid(name) else { throw StoreError.invalid("invalid counter name “\(name)”") }
        try transaction {
            if let value {
                try run("INSERT INTO counters (name, value, modified_at) VALUES (?, ?, ?) ON CONFLICT(name) DO UPDATE SET value = excluded.value, modified_at = excluded.modified_at",
                        [.text(name), .int(Int64(value)), .int(Self.ms(Date()))])
            } else {
                try run("DELETE FROM counters WHERE name = ?", [.text(name)])
            }
        }
    }

    public func variables() throws -> [String: String] {
        Dictionary(try query("SELECT name, value FROM variables WHERE deleted = 0", []) { (Self.text($0, 0), Self.text($0, 1)) },
                   uniquingKeysWith: { a, _ in a })
    }

    /// Sets (or with nil, removes) a template variable. Every change bumps the revision; removing a synced variable
    /// leaves a tombstone (value erased) so the deletion syncs, removing a local-only one deletes the row.
    public func setVariable(_ name: String, to value: String?) throws {
        try Self.checkVariable(name, value)
        try transaction { try setVariableLocked(name, to: value) }
    }

    static func checkVariable(_ name: String, _ value: String?) throws {
        guard TemplateNames.isValid(name) else { throw StoreError.invalid("invalid variable name “\(name)”") }
        if let value, let p = SnippetRules.lengthProblem("variable value", value, characters: SnippetRules.maxContentLength,
                                                         utf16: SnippetRules.maxContentUTF16) { throw StoreError.invalid(p) }
    }

    func setVariableLocked(_ name: String, to value: String?) throws {
        if let value {
            try run("""
                INSERT INTO variables (name, value, modified_at, device_id) VALUES (?, ?, ?, ?) ON CONFLICT(name) DO UPDATE SET
                  value = excluded.value, modified_at = excluded.modified_at, device_id = excluded.device_id, deleted = 0, revision = revision + 1
                """, [.text(name), .text(value), .int(Self.ms(Date())), .text(deviceID)])
        } else {
            try run("DELETE FROM variables WHERE name = ? AND synced = 0", [.text(name)])
            try run("UPDATE variables SET value = '', deleted = 1, revision = revision + 1, modified_at = ?, device_id = ? WHERE name = ? AND deleted = 0",
                    [.int(Self.ms(Date())), .text(deviceID), .text(name)])
        }
    }

    // MARK: explicit transactions (agent counter reservations)

    public func beginTransaction() throws {
        precondition(!inTransaction, "nested transaction")
        try exec("BEGIN IMMEDIATE")
        inTransaction = true
    }

    public func commit() throws {
        defer { inTransaction = false }
        try exec("COMMIT")
    }

    public func rollback() {
        try? exec("ROLLBACK")
        inTransaction = false
    }

    private struct DryRunRollback: Error {}

    /// All-or-nothing: every snippet is validated and conflict-checked (against the database and each other) before commit.
    /// `dryRun` runs the identical checks and inserts, then rolls back.
    public func importSnippets(_ snippets: [Snippet], folders: [String] = [], dryRun: Bool = false) throws {
        do { try importLocked(snippets, folders: folders, variables: [:], counters: [:], dryRun: dryRun) } catch is DryRunRollback {}
    }

    /// Imports an archive in one transaction. Variables and counters are opt-in. Imported variables overwrite
    /// same-named ones; a counter only ever moves up (max of both), so an import never makes it repeat a number.
    public func importArchive(_ archive: SnippetArchive, includeVariables: Bool = false, includeCounters: Bool = false,
                              dryRun: Bool = false) throws {
        let variables = includeVariables ? archive.variables ?? [:] : [:]
        let counters = includeCounters ? archive.counters ?? [:] : [:]
        for (name, value) in variables { try Self.checkVariable(name, value) }
        for name in counters.keys where !TemplateNames.isValid(name) { throw StoreError.invalid("invalid counter name “\(name)”") }
        do {
            try importLocked(archive.snippets, folders: archive.folders ?? [], variables: variables, counters: counters, dryRun: dryRun)
        } catch is DryRunRollback {}
    }

    func importLocked(_ snippets: [Snippet], folders: [String], variables: [String: String], counters: [String: Int],
                      dryRun: Bool) throws {
        try transaction {
            for (name, value) in variables.sorted(by: { $0.key < $1.key }) { try setVariableLocked(name, to: value) }
            for (name, value) in counters {
                try run("""
                    INSERT INTO counters (name, value, modified_at) VALUES (?, ?, ?)
                    ON CONFLICT(name) DO UPDATE SET value = max(value, excluded.value), modified_at = excluded.modified_at
                    """, [.text(name), .int(Int64(value)), .int(Self.ms(Date()))])
            }
            // Empty folders from the archive; existing names (case-insensitive) are reused, not duplicated.
            for name in folders where try scalarInt("SELECT 1 FROM folders WHERE deleted = 0 AND name = ? COLLATE NOCASE",
                                                    [.text(name.trimmingCharacters(in: .whitespacesAndNewlines))]) == nil {
                _ = try createFolderLocked(name)
            }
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
            for var s in snippets { s.folderID = nil; try insertRow(s) } // archives refer to folders by name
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
        // v2 keeps folder names in `folders`; recovered snippets carry the name (not the id) so `doctor --repair`
        // recreates folders in the new database. v1 databases have the name in `snippets.folder`.
        var folderNames: [String: String] = [:]
        var names: OpaquePointer?
        if sqlite3_prepare_v2(db, "SELECT id, name FROM folders WHERE deleted = 0", -1, &names, nil) == SQLITE_OK {
            while sqlite3_step(names) == SQLITE_ROW { folderNames[text(names!, 0)] = text(names!, 1) }
        }
        sqlite3_finalize(names)
        let base = "id, name, shortcut, content, description, folder, trigger, enabled, created_at, modified_at, revision, deleted"
        var test: OpaquePointer?
        let v2 = sqlite3_prepare_v2(db, "SELECT folder_id, is_template FROM snippets LIMIT 0", -1, &test, nil) == SQLITE_OK
        sqlite3_finalize(test)
        let columns = base + (v2 ? ", folder_id, is_template" : ", NULL, 0")

        var found: [UUID: Snippet] = [:]
        func collect(_ st: OpaquePointer) {
            guard sqlite3_column_int64(st, 11) == 0 else { return }
            let folderName = optText(st, 12).flatMap { folderNames[$0] } ?? optText(st, 5)
            let s = Snippet(id: UUID(uuidString: text(st, 0)) ?? UUID(), name: text(st, 1), shortcut: text(st, 2), content: text(st, 3),
                            description: optText(st, 4), folder: folderName, isTemplate: sqlite3_column_int64(st, 13) != 0,
                            trigger: Trigger(rawValue: text(st, 6)) ?? .immediate, enabled: sqlite3_column_int64(st, 7) != 0,
                            createdAt: date(sqlite3_column_int64(st, 8)), modifiedAt: date(sqlite3_column_int64(st, 9)),
                            revision: Int(sqlite3_column_int64(st, 10)))
            if (try? SnippetRules.validate(s)) != nil { found[s.id] = s }
        }
        var scan: OpaquePointer?, probe: OpaquePointer?
        defer { sqlite3_finalize(scan); sqlite3_finalize(probe) }
        var maxRowid: Int64 = 0
        if sqlite3_prepare_v2(db, "SELECT \(columns), rowid FROM snippets NOT INDEXED", -1, &scan, nil) == SQLITE_OK {
            while sqlite3_step(scan) == SQLITE_ROW { collect(scan!); maxRowid = max(maxRowid, sqlite3_column_int64(scan, 14)) }
        }
        if sqlite3_prepare_v2(db, "SELECT \(columns) FROM snippets WHERE rowid = ?", -1, &probe, nil) == SQLITE_OK {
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

    /// What `salvage` leaves out: live folder names (empty ones too), variables with their flags, counters. Best effort,
    /// table by table; a damaged table yields what was read before the damage. Without counters a repaired database
    /// would restart invoice-style numbers at 1, so `doctor --repair` must carry them over (`adoptSalvage`).
    public static func salvageExtras(from url: URL) -> (folders: [String], variables: [VariableEntry], counters: [String: Int]) {
        var db: OpaquePointer?
        guard let path = resolved(url)?.path, sqlite3_open_v2(path, &db, SQLITE_OPEN_READONLY | SQLITE_OPEN_NOFOLLOW, nil) == SQLITE_OK else {
            sqlite3_close(db); return ([], [], [:])
        }
        defer { sqlite3_close(db) }
        func rows(_ sql: String, _ body: (OpaquePointer) -> Void) -> Bool {
            var st: OpaquePointer?
            defer { sqlite3_finalize(st) }
            guard sqlite3_prepare_v2(db, sql, -1, &st, nil) == SQLITE_OK, let st else { return false }
            while sqlite3_step(st) == SQLITE_ROW { body(st) }
            return true
        }
        var folders: [String] = [], variables: [VariableEntry] = [], counters: [String: Int] = [:]
        _ = rows("SELECT name FROM folders NOT INDEXED WHERE deleted = 0") { folders.append(text($0, 0)) }
        let v3 = rows("SELECT name, value, synced, sensitive FROM variables NOT INDEXED WHERE deleted = 0") {
            variables.append(VariableEntry(name: text($0, 0), value: text($0, 1), synced: sqlite3_column_int64($0, 2) != 0,
                                           sensitive: sqlite3_column_int64($0, 3) != 0))
        }
        if !v3 { _ = rows("SELECT name, value FROM variables NOT INDEXED") { variables.append(VariableEntry(name: text($0, 0), value: text($0, 1))) } }
        _ = rows("SELECT name, value FROM counters NOT INDEXED") { counters[text($0, 0)] = Int(sqlite3_column_int64($0, 1)) }
        return (Set(folders.filter { SnippetRules.folderNameProblem($0) == nil }).sorted(),
                variables.filter { (try? checkVariable($0.name, $0.value)) != nil }, counters.filter { TemplateNames.isValid($0.key) })
    }

    /// Fills this (fresh) database with salvaged data: folders, snippets one by one (unreadable or clashing ones are
    /// skipped, as before), variables with their flags, counters (only ever raised). Returns how many of each were restored.
    @discardableResult
    public func adoptSalvage(snippets: [Snippet], extras: (folders: [String], variables: [VariableEntry], counters: [String: Int]))
        throws -> (snippets: Int, folders: Int, variables: Int, counters: Int) {
        var out = (snippets: 0, folders: 0, variables: 0, counters: 0)
        for name in extras.folders where (try? createFolder(name)) != nil { out.folders += 1 }
        for s in snippets where (try? insert(s)) != nil { out.snippets += 1 }
        for v in extras.variables {
            try setVariable(v.name, to: v.value, synced: v.synced, sensitive: v.sensitive)
            out.variables += 1
        }
        try transaction {
            for (name, value) in extras.counters {
                try run("""
                    INSERT INTO counters (name, value, modified_at) VALUES (?, ?, ?)
                    ON CONFLICT(name) DO UPDATE SET value = max(value, excluded.value), modified_at = excluded.modified_at
                    """, [.text(name), .int(Int64(value)), .int(Self.ms(Date()))])
                out.counters += 1
            }
        }
        return out
    }

    // MARK: private helpers

    func validate(_ s: Snippet) throws {
        do { try SnippetRules.validate(s) } catch let e as ValidationError { throw StoreError.invalid("\(s.shortcut): \(e.description)") }
        if s.isTemplate {
            do { _ = try TemplateCompiler.compile(s.content) } catch let e as TemplateError {
                throw StoreError.invalid("\(s.shortcut): template \(e.located(in: s.content))")
            }
        }
    }

    func checkConflicts(for s: Snippet, excluding id: UUID?) throws {
        let others = try query("SELECT shortcut, trigger FROM snippets WHERE deleted = 0 AND id != ?", [.text(id?.uuidString ?? "")]) {
            (shortcut: Self.text($0, 0), trigger: Trigger(rawValue: Self.text($0, 1)) ?? .immediate)
        }
        let found = SnippetRules.conflicts(in: others + [(s.shortcut, s.trigger)], focus: [s.shortcut])
        if let first = found.first { throw StoreError.conflict(first.description) }
    }

    func insertLocked(_ s: Snippet) throws {
        try validate(s)
        try checkConflicts(for: s, excluding: nil)
        if try scalarInt("SELECT 1 FROM snippets WHERE id = ?", [.text(s.id.uuidString)]) != nil { throw StoreError.conflict("id \(s.id) already exists") }
        try insertRow(s)
    }

    func insertRow(_ s: Snippet) throws {
        let folder = try resolveFolder(for: s)
        try run("""
            INSERT INTO snippets (id, name, shortcut, content, description, folder_id, is_template, trigger, enabled, created_at, modified_at,
              revision, device_id)
            VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
            """, [.text(s.id.uuidString), .text(s.name), .text(s.shortcut), .text(s.content), .optText(s.description),
                  .optText(folder?.id.uuidString), .int(s.isTemplate ? 1 : 0), .text(s.trigger.rawValue), .int(s.enabled ? 1 : 0),
                  .int(Self.ms(s.createdAt)), .int(Self.ms(s.modifiedAt)), .int(Int64(s.revision)), .text(deviceID)])
    }

    var inTransaction = false

    func transaction<T>(_ body: () throws -> T) throws -> T {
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

    func exec(_ sql: String) throws {
        var err: UnsafeMutablePointer<CChar>?
        let rc = sqlite3_exec(db, sql, nil, nil, &err)
        if rc != SQLITE_OK {
            let m = err.map { String(cString: $0) } ?? "exec failed"
            sqlite3_free(err)
            throw mapError(rc, m)
        }
    }

    func mapError(_ rc: Int32, _ m: String) -> StoreError {
        let primary = rc & 0xFF
        if primary == SQLITE_CORRUPT || primary == SQLITE_NOTADB { return .corrupt(m) }
        if primary == SQLITE_CONSTRAINT { return .conflict(m) }
        return .sqlite(code: rc, message: m)
    }

    /// Prepared statements are cached per connection and reset after each use.
    func prepared(_ sql: String) throws -> OpaquePointer {
        if let s = statements[sql] { return s }
        var s: OpaquePointer?
        let rc = sqlite3_prepare_v2(db, sql, -1, &s, nil)
        guard rc == SQLITE_OK, let s else { throw mapError(rc, String(cString: sqlite3_errmsg(db))) }
        statements[sql] = s
        return s
    }

    static let transient = unsafeBitCast(-1, to: sqlite3_destructor_type.self)

    func bind(_ s: OpaquePointer, _ values: [Value]) {
        for (i, v) in values.enumerated() {
            let idx = Int32(i + 1)
            switch v {
            case .text(let t): sqlite3_bind_text(s, idx, t, -1, Self.transient)
            case .optText(let t): if let t { sqlite3_bind_text(s, idx, t, -1, Self.transient) } else { sqlite3_bind_null(s, idx) }
            case .int(let n): sqlite3_bind_int64(s, idx, n)
            }
        }
    }

    func query<T>(_ sql: String, _ values: [Value], row: (OpaquePointer) -> T) throws -> [T] {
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

    func run(_ sql: String, _ values: [Value]) throws {
        _ = try query(sql, values) { _ in () }
    }

    func scalarInt(_ sql: String, _ values: [Value] = []) throws -> Int64? {
        try query(sql, values) { sqlite3_column_type($0, 0) == SQLITE_NULL ? nil : sqlite3_column_int64($0, 0) }.first ?? nil
    }

    func scalarText(_ sql: String, _ values: [Value] = []) throws -> String? {
        try query(sql, values) { sqlite3_column_type($0, 0) == SQLITE_NULL ? nil : Self.text($0, 0) }.first ?? nil
    }

    static func text(_ s: OpaquePointer, _ i: Int32) -> String {
        sqlite3_column_text(s, i).map { String(cString: $0) } ?? ""
    }

    static func optText(_ s: OpaquePointer, _ i: Int32) -> String? {
        sqlite3_column_type(s, i) == SQLITE_NULL ? nil : text(s, i)
    }

    static func ms(_ d: Date) -> Int64 { Int64((d.timeIntervalSince1970 * 1000).rounded()) }
    static func date(_ ms: Int64) -> Date { Date(timeIntervalSince1970: Double(ms) / 1000) }

    static func snippet(_ s: OpaquePointer) -> Snippet {
        Snippet(id: UUID(uuidString: text(s, 0)) ?? UUID(), name: text(s, 1), shortcut: text(s, 2), content: text(s, 3),
                description: optText(s, 4), folder: optText(s, 5), folderID: optText(s, 11).flatMap(UUID.init(uuidString:)),
                isTemplate: sqlite3_column_int64(s, 12) != 0, trigger: Trigger(rawValue: text(s, 6)) ?? .immediate,
                enabled: sqlite3_column_int64(s, 7) != 0, createdAt: date(sqlite3_column_int64(s, 8)),
                modifiedAt: date(sqlite3_column_int64(s, 9)), revision: Int(sqlite3_column_int64(s, 10)))
    }
}
