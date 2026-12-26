import Foundation
import os
import SQLite3
import Testing
@testable import KeyloomCore
@testable import KeyloomStorage

// Released schemas, pinned. Every other test builds old databases (and restore builds its reference schema) from the
// live `SnippetStore.migrations`, so an edit to an old migration would pass them all yet reject every real released
// database and backup. These tests build databases from a frozen copy of the DDL that v1.0.0-beta.1 and beta.2
// shipped (verbatim from `git show v1.0.0-beta.2:Sources/KeyloomStorage/SnippetStore.swift`). Temp directories only.

/// Schemas v1–v3 as released. Never edit: released schemas are immutable; change the schema with a new migration.
private let releasedMigrations: [String] = [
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

private func freshDir() throws -> URL {
    let d = FileManager.default.temporaryDirectory.appendingPathComponent("keyloom-released-\(UUID().uuidString)")
    try FileManager.default.createDirectory(at: d, withIntermediateDirectories: true)
    return d
}

private func exec(_ db: OpaquePointer?, _ sql: String, sourceLocation: SourceLocation = #_sourceLocation) {
    var err: UnsafeMutablePointer<CChar>?
    let rc = sqlite3_exec(db, sql, nil, nil, &err)
    #expect(rc == SQLITE_OK, "\(err.map { String(cString: $0) } ?? "")", sourceLocation: sourceLocation)
    sqlite3_free(err)
}

private func scalar(_ url: URL, _ sql: String) -> Int64? {
    var db: OpaquePointer?, st: OpaquePointer?
    defer { sqlite3_finalize(st); sqlite3_close(db) }
    guard sqlite3_open_v2(url.path, &db, SQLITE_OPEN_READONLY, nil) == SQLITE_OK, sqlite3_prepare_v2(db, sql, -1, &st, nil) == SQLITE_OK,
          sqlite3_step(st) == SQLITE_ROW else { return nil }
    return sqlite3_column_int64(st, 0)
}

private func integrityOK(_ url: URL) -> Bool {
    var db: OpaquePointer?, st: OpaquePointer?
    defer { sqlite3_finalize(st); sqlite3_close(db) }
    guard sqlite3_open_v2(url.path, &db, SQLITE_OPEN_READONLY, nil) == SQLITE_OK,
          sqlite3_prepare_v2(db, "PRAGMA integrity_check", -1, &st, nil) == SQLITE_OK, sqlite3_step(st) == SQLITE_ROW else { return false }
    return String(cString: sqlite3_column_text(st, 0)) == "ok"
}

private let work = "AAAAAAAA-0000-0000-0000-000000000001"

private let v1Data = """
    INSERT INTO snippets (id, name, shortcut, content, description, folder, trigger, enabled, created_at, modified_at, revision, device_id, deleted) VALUES
      ('11111111-1111-1111-1111-111111111111', 'Sig', ';sig', 'Best, Ann', 'mail', 'Work', 'immediate', 1, 1000, 2000, 7, 'old', 0),
      ('22222222-2222-2222-2222-222222222222', 'Addr', ';addr', 'Main St 1', NULL, NULL, 'delimiter', 0, 1100, 2100, 2, 'old', 0),
      ('33333333-3333-3333-3333-333333333333', 'Gone', ';gone', 'erased', NULL, NULL, 'immediate', 1, 1, 1, 3, 'old', 1);
    """

private let v2Data = """
    INSERT INTO folders (id, name, created_at, modified_at, revision, device_id, deleted) VALUES
      ('\(work)', 'Work', 10, 20, 3, 'dev', 0),
      ('AAAAAAAA-0000-0000-0000-000000000002', 'Old', 10, 30, 2, 'dev', 1);
    INSERT INTO snippets (id, name, shortcut, content, description, folder_id, is_template, trigger, enabled, created_at, modified_at, revision, device_id, deleted) VALUES
      ('11111111-1111-1111-1111-111111111111', 'Inv', ';inv', 'Invoice #{counter:invoice}', NULL, '\(work)', 1, 'immediate', 1, 1, 2, 5, 'dev', 0),
      ('22222222-2222-2222-2222-222222222222', 'Addr', ';addr', 'Main St 1', NULL, NULL, 0, 'delimiter', 1, 1, 2, 1, 'dev', 0),
      ('33333333-3333-3333-3333-333333333333', 'Gone', ';gone', 'erased', NULL, NULL, 0, 'immediate', 1, 1, 1, 3, 'dev', 1);
    INSERT INTO counters VALUES ('invoice', 1041, 5);
    INSERT INTO variables VALUES ('client', 'ACME', 5), ('token', 's3cr3t', 6);
    """

/// After v3: a synced and a sensitive variable, a user exclusion.
private let v3Data = """
    UPDATE variables SET synced = 1 WHERE name = 'client';
    UPDATE variables SET sensitive = 1 WHERE name = 'token';
    INSERT INTO excluded_apps VALUES ('com.example.editor', 'Editor', 7);
    """

/// A database of `version` built only from the released DDL, holding that version's representative data; `extra` runs
/// before `user_version` is set.
private func releasedDatabase(version: Int, at url: URL, extra: String = "") {
    var db: OpaquePointer?
    #expect(sqlite3_open(url.path, &db) == SQLITE_OK)
    defer { sqlite3_close(db) }
    exec(db, releasedMigrations[0])
    if version == 1 { exec(db, v1Data) }
    if version >= 2 { exec(db, releasedMigrations[1]); exec(db, v2Data) }
    if version >= 3 { exec(db, releasedMigrations[2]); exec(db, v3Data) }
    exec(db, extra + "\nPRAGMA user_version = \(version);")
}

/// The representative data, read back through the current schema.
private func expectData(_ store: SnippetStore, version: Int, sourceLocation: SourceLocation = #_sourceLocation) throws {
    let all = try store.all()
    #expect(try store.counts().tombstones == 1, sourceLocation: sourceLocation)
    if version == 1 {
        #expect(all.map(\.shortcut) == [";addr", ";sig"], sourceLocation: sourceLocation)
        #expect(all.map(\.folder) == [nil, "Work"] && all[0].trigger == .delimiter && !all[0].enabled, sourceLocation: sourceLocation)
        #expect(try store.folders().map(\.name) == ["Work"], sourceLocation: sourceLocation)
        return
    }
    #expect(all.map(\.shortcut) == [";addr", ";inv"], sourceLocation: sourceLocation)
    #expect(all[1].folder == "Work" && all[1].isTemplate && all[1].revision == 5, sourceLocation: sourceLocation)
    #expect(try store.folders().map(\.name) == ["Work"], sourceLocation: sourceLocation)
    #expect(try store.counterValue("invoice") == 1041, sourceLocation: sourceLocation)
    #expect(try store.variableEntries() == [VariableEntry(name: "client", value: "ACME", synced: version >= 3),
                                            VariableEntry(name: "token", value: "s3cr3t", sensitive: version >= 3)], sourceLocation: sourceLocation)
    if version >= 3 { #expect(try store.excludedApps().contains { $0.bundleID == "com.example.editor" }, sourceLocation: sourceLocation) }
}

// MARK: G1: released schemas stay accepted

@Test func releasedMigrationsAreFrozen() {
    // Released schemas are immutable: real databases and backups were made by exactly this DDL. Add a new migration instead.
    #expect(Array(SnippetStore.migrations.prefix(releasedMigrations.count)) == releasedMigrations)
}

/// G1 + G5: a database made by a released build validates as a backup, restores with every record kind (folders,
/// variables, counters, tombstones), and opens read-write (migrating in place) with its data intact.
@Test(arguments: [1, 2, 3])
func releasedDatabaseValidatesRestoresAndOpens(version: Int) throws {
    let d = try freshDir()
    let released = d.appendingPathComponent("released.sqlite3")
    releasedDatabase(version: version, at: released)
    #expect(try SnippetStore.validateBackup(at: released) == (snippets: 2, folders: 1, schema: version))

    let liveDir = try freshDir()
    let live = liveDir.appendingPathComponent("keyloom.sqlite3")
    try SnippetStore(url: live).insert(Snippet(name: "l", shortcut: ";live", content: "replaced"))
    let kept = try SnippetStore.restore(from: released, to: live)
    #expect(try SnippetStore(url: kept).all().map(\.shortcut) == [";live"])
    let restored = try SnippetStore(url: live)
    #expect(try restored.currentSchemaVersion() == SnippetStore.schemaVersion)
    try expectData(restored, version: version)

    let opened = try SnippetStore(url: released)
    #expect(try opened.currentSchemaVersion() == SnippetStore.schemaVersion)
    #expect((opened.keptBeforeMigration != nil) == (version < SnippetStore.schemaVersion))
    try expectData(opened, version: version)
}

// MARK: G3: a failing migration rolls back

@Test func migrationFailingMidwayRollsBackAndKeepsTheOriginal() throws {
    let d = try freshDir()
    let url = d.appendingPathComponent("keyloom.sqlite3")
    // A table v3 creates late already exists: the v3 DDL fails after creating excluded_apps, altering variables and
    // creating three sync tables, all of which must roll back.
    releasedDatabase(version: 2, at: url, extra: "CREATE TABLE sync_conflicts (x TEXT) STRICT;")
    #expect(throws: StoreError.self) { try SnippetStore(url: url) }
    #expect(scalar(url, "PRAGMA user_version") == 2)
    #expect(scalar(url, "SELECT count(*) FROM sqlite_master WHERE name IN ('excluded_apps', 'sync_log', 'sync_state', 'sync_peers')") == 0)
    #expect(scalar(url, "SELECT count(*) FROM pragma_table_info('variables')") == 3) // no v3 columns
    #expect(scalar(url, "SELECT count(*) FROM snippets") == 3 && scalar(url, "SELECT count(*) FROM folders") == 2)
    #expect(scalar(url, "SELECT value FROM counters WHERE name = 'invoice'") == 1041)
    #expect(integrityOK(url))
    let names = try FileManager.default.contentsOfDirectory(atPath: d.path)
    #expect(!names.contains { $0.hasSuffix("-journal") })
    let copies = names.filter { $0.hasPrefix("keyloom.sqlite3.before-v3-") }
    #expect(copies.count == 1)
    let kept = d.appendingPathComponent(try #require(copies.first))
    #expect(integrityOK(kept) && scalar(kept, "PRAGMA user_version") == 2 && scalar(kept, "SELECT count(*) FROM snippets") == 3)
}

// MARK: G6: salvage of released v1/v2 databases

@Test(arguments: [1, 2])
func salvageRecoversSnippetsFromADamagedReleasedDatabase(version: Int) throws {
    let d = try freshDir()
    let url = d.appendingPathComponent("keyloom.sqlite3")
    let folderValue = version == 1 ? "'Even'" : "'\(work)'"
    let folderColumn = version == 1 ? "folder" : "folder_id"
    releasedDatabase(version: version, at: url, extra: """
        WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 299)
        INSERT INTO snippets (id, name, shortcut, content, \(folderColumn), created_at, modified_at, device_id)
          SELECT printf('%08X-0000-4000-8000-000000000000', i), 'n', printf(';s%04d', i),
                 printf('row%04d', i) || replace(hex(zeroblob(100)), '0', 'x'), CASE WHEN i % 2 = 0 THEN \(folderValue) END, 1, 1, 'd'
          FROM n;
        \(version == 2 ? "UPDATE folders SET name = 'Even' WHERE id = '\(work)';" : "")
        """)
    var bytes = try Data(contentsOf: url)
    let page = 4096
    #expect(scalar(url, "PRAGMA page_size") == Int64(page))
    let start = try #require(bytes.range(of: Data("row0150".utf8))).lowerBound / page * page
    #expect(start > page)
    bytes.replaceSubrange(start..<(start + page), with: Data(repeating: 0xFF, count: page))
    try bytes.write(to: url)
    #expect(throws: StoreError.self) { try SnippetStore(url: url) }

    let saved = SnippetStore.salvage(from: url).filter { $0.name == "n" }
    #expect(saved.count > 250 && saved.count < 300)
    #expect(saved.filter { $0.folder == "Even" }.count > 100)
    #expect(saved.allSatisfy { ($0.folder == "Even") == (Int($0.shortcut.dropFirst(2))! % 2 == 0) })
    if version == 2 {
        let extras = SnippetStore.salvageExtras(from: url)
        #expect(extras.folders == ["Even"])
        #expect(extras.variables == [VariableEntry(name: "client", value: "ACME"), VariableEntry(name: "token", value: "s3cr3t")])
        #expect(extras.counters == ["invoice": 1041])
    }
}

// MARK: G7: concurrent first opens of a v2 database

/// Whatever the interleaving: migrated once (v3, journal seeded once), data intact, every kept copy a valid database.
@Test func concurrentOpensOfAReleasedV2DatabaseBothMigrateOnce() throws {
    for _ in 0..<10 {
        let d = try freshDir()
        let url = d.appendingPathComponent("keyloom.sqlite3")
        releasedDatabase(version: 2, at: url)
        let errors = OSAllocatedUnfairLock(initialState: [String]())
        DispatchQueue.concurrentPerform(iterations: 2) { _ in
            do { try SnippetStore(url: url).close() } catch { errors.withLock { $0.append("\(error)") } }
        }
        let failures = errors.withLock { $0 }
        // Regression: both opens used to race on the `.before-v3-<second>` name and the loser failed with EEXIST.
        #expect(failures.isEmpty, "\(failures)")
        #expect(scalar(url, "PRAGMA user_version") == 3)
        let store = try SnippetStore(url: url)
        try expectData(store, version: 2)
        // Seeded once: two folder records and three snippet records in the journal, not twice that.
        #expect(try store.localChanges(after: 0, limit: 100).count == 5)
        let copies = try FileManager.default.contentsOfDirectory(atPath: d.path).filter { $0.contains(".before-v3-") }
        #expect((1...2).contains(copies.count), "\(copies)")
        for c in copies { #expect(integrityOK(d.appendingPathComponent(c))) }
    }
}
