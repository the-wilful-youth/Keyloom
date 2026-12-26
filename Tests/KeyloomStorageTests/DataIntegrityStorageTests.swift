import Foundation
import os
import SQLite3
import Testing
@testable import KeyloomCore
@testable import KeyloomStorage

// Phase 10 data-integrity checks on a single database: migrations, backup/restore, corruption recovery, counters,
// and the baseHash rule. Temp directories only.

private func freshURL() -> URL {
    FileManager.default.temporaryDirectory.appendingPathComponent("keyloom-di-\(UUID().uuidString)").appendingPathComponent("keyloom.sqlite3")
}

/// Builds an old-version database by running the real migration SQL of that version, then `extra` (hand-written data).
private func oldDatabase(version: Int, _ extra: String) throws -> URL {
    let url = freshURL()
    try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
    var db: OpaquePointer?
    #expect(sqlite3_open(url.path, &db) == SQLITE_OK)
    defer { sqlite3_close(db) }
    for sql in SnippetStore.migrations.prefix(version) { #expect(sqlite3_exec(db, sql, nil, nil, nil) == SQLITE_OK) }
    var err: UnsafeMutablePointer<CChar>?
    let rc = sqlite3_exec(db, extra + "; PRAGMA user_version = \(version);", nil, nil, &err)
    #expect(rc == SQLITE_OK, "\(err.map { String(cString: $0) } ?? "")")
    return url
}

private func integrityOK(_ url: URL) -> Bool {
    var db: OpaquePointer?
    defer { sqlite3_close(db) }
    guard sqlite3_open_v2(url.path, &db, SQLITE_OPEN_READONLY, nil) == SQLITE_OK else { return false }
    var st: OpaquePointer?
    defer { sqlite3_finalize(st) }
    sqlite3_prepare_v2(db, "PRAGMA integrity_check", -1, &st, nil)
    return sqlite3_step(st) == SQLITE_ROW && String(cString: sqlite3_column_text(st, 0)) == "ok"
}

// MARK: 8. migrations

@Test func v1DatabaseMigratesToV3WithFullFidelityAndSeedsTheLogOnce() throws {
    let url = try oldDatabase(version: 1, """
        INSERT INTO snippets (id, name, shortcut, content, description, folder, trigger, enabled, created_at, modified_at, revision, device_id, deleted) VALUES
          ('11111111-1111-1111-1111-111111111111', 'Sig', ';sig', 'Best,\nAnn — ☕️', 'mail', 'Work', 'immediate', 1, 1000, 2000, 7, 'old', 0),
          ('22222222-2222-2222-2222-222222222222', 'Addr', ';addr', 'Main St 1', NULL, '  work ', 'delimiter', 0, 1100, 2100, 2, 'old', 0),
          ('33333333-3333-3333-3333-333333333333', 'Home', ';home', 'café', NULL, 'Personal', 'immediate', 1, 1200, 2200, 1, 'old', 0),
          ('44444444-4444-4444-4444-444444444444', 'Loose', ';loose', 'x', NULL, NULL, 'immediate', 1, 1300, 2300, 1, 'old', 0),
          ('55555555-5555-5555-5555-555555555555', '', ';gone', '', NULL, 'Old', 'immediate', 1, 1400, 2400, 4, 'old', 1)
        """)
    let store = try SnippetStore(url: url)
    #expect(try store.currentSchemaVersion() == 3)
    let all = try store.all()
    #expect(all.map(\.shortcut) == [";addr", ";home", ";loose", ";sig"])
    let sig = try #require(all.last)
    #expect(sig.content == "Best,\nAnn — ☕️" && sig.description == "mail" && sig.revision == 7 && sig.folder == "Work")
    #expect(sig.createdAt == Date(timeIntervalSince1970: 1) && sig.modifiedAt == Date(timeIntervalSince1970: 2))
    #expect(all[0].folder == "Work" && all[0].trigger == .delimiter && !all[0].enabled) // "  work " merged into "Work"
    #expect(all[1].folder == "Personal" && all[2].folder == nil)
    #expect(try store.folders().map(\.name) == ["Personal", "Work"]) // only tombstones used "Old": no folder
    #expect(try store.counts() == (4, 3, 1))
    let changes = try store.localChanges(after: 0, limit: 100)
    #expect(changes.map(\.record.kind) == [.folder, .folder, .snippet, .snippet, .snippet, .snippet, .snippet])
    #expect(changes.contains { $0.record.deleted && $0.record.id == "55555555-5555-5555-5555-555555555555" })
    let seq = try store.latestLocalSequence()
    store.close()
    let reopened = try SnippetStore(url: url)
    #expect(try reopened.latestLocalSequence() == seq && reopened.all().count == 4 && reopened.folders().count == 2)
    #expect(integrityOK(url))
}

@Test func v2DatabaseMigratesToV3WithFullFidelityAndSeedsTheLogOnce() throws {
    let url = try oldDatabase(version: 2, """
        UPDATE meta SET value = 'legacydevice' WHERE key = 'device_id';
        INSERT INTO folders (id, name, created_at, modified_at, revision, device_id, deleted) VALUES
          ('AAAAAAAA-0000-0000-0000-000000000001', 'Work', 10, 20, 3, 'legacydevice', 0),
          ('AAAAAAAA-0000-0000-0000-000000000002', 'Empty', 10, 10, 1, 'legacydevice', 0),
          ('AAAAAAAA-0000-0000-0000-000000000003', '', 10, 30, 2, 'legacydevice', 1);
        INSERT INTO snippets (id, name, shortcut, content, description, folder_id, is_template, trigger, enabled, created_at, modified_at, revision, device_id, deleted) VALUES
          ('11111111-1111-1111-1111-111111111111', 'Inv', ';inv', 'Invoice #{counter:invoice} for {var:client}', NULL,
           'AAAAAAAA-0000-0000-0000-000000000001', 1, 'immediate', 1, 1, 2, 5, 'legacydevice', 0),
          ('22222222-2222-2222-2222-222222222222', 'Plain', ';plain', 'plain {not a template}', 'd', NULL, 0, 'delimiter', 1, 1, 2, 1, 'legacydevice', 0),
          ('33333333-3333-3333-3333-333333333333', '', ';dead', '', NULL, NULL, 0, 'immediate', 1, 1, 9, 3, 'legacydevice', 1);
        INSERT INTO counters VALUES ('invoice', 1041, 5), ('ticket', 7, 5);
        INSERT INTO variables VALUES ('client', 'ACME Ltd', 5), ('token', 's3cr3t', 5)
        """)
    let store = try SnippetStore(url: url)
    #expect(try store.currentSchemaVersion() == 3 && store.syncDeviceID == "legacydevice")
    let all = try store.all()
    #expect(all.count == 2)
    #expect(all[0].shortcut == ";inv" && all[0].isTemplate && all[0].folder == "Work" && all[0].revision == 5)
    #expect(all[1].description == "d" && all[1].trigger == .delimiter && !all[1].isTemplate)
    #expect(try store.folders().map(\.name) == ["Empty", "Work"])
    #expect(try store.counters().map { "\($0.name)=\($0.value)" } == ["invoice=1041", "ticket=7"])
    #expect(try store.variableEntries() == [VariableEntry(name: "client", value: "ACME Ltd"), VariableEntry(name: "token", value: "s3cr3t")])
    let changes = try store.localChanges(after: 0, limit: 100)
    #expect(changes.map(\.record.kind) == [.folder, .folder, .folder, .snippet, .snippet, .snippet]) // variables are local-only
    #expect(changes.filter(\.record.deleted).count == 2)
    let seq = try store.latestLocalSequence()
    store.close()
    let reopened = try SnippetStore(url: url)
    #expect(try reopened.latestLocalSequence() == seq && reopened.currentSchemaVersion() == 3)
    #expect(try reopened.counterValue("invoice") == 1041)
    #expect(integrityOK(url))
}

// MARK: 9. backup and restore

private func populatedStore() throws -> SnippetStore {
    let store = try SnippetStore(url: freshURL())
    try store.insert(Snippet(name: "Sig", shortcut: ";sig", content: "Best", folder: "Work"))
    try store.insert(Snippet(name: "Inv", shortcut: ";inv", content: "#{counter:invoice} {var:client}", isTemplate: true))
    try store.insert(Snippet(name: "Dead", shortcut: ";dead", content: "x"))
    try store.delete(id: try #require(try store.find(";dead")).id)
    _ = try store.createFolder("Empty")
    try store.setVariable("client", to: "ACME")
    try store.setVariableFlags(name: "client", synced: true, sensitive: false)
    try store.setVariable("token", to: "s3cr3t")
    try store.setVariableFlags(name: "token", synced: false, sensitive: true)
    try store.setCounter("invoice", to: 41)
    try store.setExcluded(bundleID: "com.example.vault", name: "Vault", excluded: true)
    try store.upsertPeer(SyncPeer(deviceID: "peer1", name: "Mac B", lastSequence: 12, lastSeen: nil, removed: false))
    let enc = JSONEncoder(); enc.dateEncodingStrategy = .millisecondsSince1970
    var remote = try #require(try store.find(";sig")); remote.content = "Cheers"; remote.revision = 9
    _ = try store.applyRemote(SyncRecord(kind: .snippet, id: remote.id.uuidString, revision: 9, modifiedAt: Date(), deviceID: "peer1",
                                         deleted: false, payload: try enc.encode(remote), baseRevision: 3))
    #expect(try store.conflicts().count == 1)
    return store
}

private func snapshot(_ s: SnippetStore) throws -> [String] {
    // Built step by step: one long `+` chain times out in older Swift type checkers (CI).
    var lines: [String] = try s.all().map { "\($0.id)|\($0.shortcut)|\($0.content)|\($0.folder ?? "-")|\($0.revision)|\($0.isTemplate)" }
    lines += try s.folders().map { "f|\($0.name)|\($0.revision)" }
    lines += try s.variableEntries().map { "v|\($0.name)|\($0.value)|\($0.synced)|\($0.sensitive)" }
    lines += try s.counters().map { "c|\($0.name)|\($0.value)" }
    lines += try s.excludedApps().map { "x|\($0.bundleID)" }
    lines += try s.peers().map { "p|\($0.deviceID)|\($0.lastSequence)" }
    lines += try s.conflicts().map { "k|\($0.recordID)" }
    lines += ["t|\(try s.counts().tombstones)", "log|\(try s.latestLocalSequence())"]
    return lines
}

@Test func backupAndRestoreRoundTripEveryRecordKind() throws {
    let source = try populatedStore()
    let expected = try snapshot(source)
    let backup = freshURL()
    try FileManager.default.createDirectory(at: backup.deletingLastPathComponent(), withIntermediateDirectories: true)
    try source.backup(to: backup, includeSensitiveVariables: true)
    let live = freshURL()
    try SnippetStore(url: live).insert(Snippet(name: "other", shortcut: ";other", content: "other library"))
    let kept = try SnippetStore.restore(from: backup, to: live)
    #expect(try SnippetStore(url: kept).all().map(\.shortcut) == [";other"]) // original kept
    let restored = try SnippetStore(url: live)
    #expect(try snapshot(restored) == expected)
    // Default backups drop sensitive variables and nothing else.
    let plain = backup.deletingLastPathComponent().appendingPathComponent("plain.sqlite3")
    try source.backup(to: plain)
    let p = try SnippetStore(url: plain)
    #expect(try snapshot(p) == expected.filter { !$0.hasPrefix("v|token") })
}

@Test func restoredDatabaseGetsAFreshSyncIdentity() throws {
    // Regression (P1): a restored backup kept the device id but rolled its journal back, so new edits were exported under
    // sequence numbers peers had already passed (skipped as old) and could overwrite this device's earlier bundles.
    let source = try populatedStore()
    let backup = freshURL()
    try FileManager.default.createDirectory(at: backup.deletingLastPathComponent(), withIntermediateDirectories: true)
    try source.backup(to: backup)
    let oldID = source.syncDeviceID
    source.close()
    _ = try SnippetStore.restore(from: backup, to: source.url)
    let restored = try SnippetStore(url: source.url)
    #expect(restored.syncDeviceID != oldID && SnippetStore.isValidDeviceID(restored.syncDeviceID))
    #expect(try restored.localChanges(after: 0, limit: 100).count >= 4) // everything still queued for re-export
}

@Test func backupUnderConcurrentWritersIsAlwaysConsistent() throws {
    let url = freshURL()
    try SnippetStore(url: url).close()
    let dir = url.deletingLastPathComponent().appendingPathComponent("backups") // never next to the source
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    let stop = DispatchSemaphore(value: 0)
    let writerDone = DispatchSemaphore(value: 0)
    let writerError = OSAllocatedUnfairLock<(any Error)?>(initialState: nil)
    Thread.detachNewThread {
        defer { writerDone.signal() }
        do {
            let w = try SnippetStore(url: url)
            var i = 0
            // Each transaction adds a pair (snippet + folder), so a consistent copy always has equal counts.
            while stop.wait(timeout: .now()) == .timedOut {
                try w.importSnippets([Snippet(name: "n", shortcut: ";w\(i)z", content: "c", folder: "F\(i)")])
                i += 1
            }
        } catch { writerError.withLock { $0 = error } }
    }
    let reader = try SnippetStore(url: url, checkIntegrity: false)
    for n in 0..<15 {
        let copy = dir.appendingPathComponent("b\(n).sqlite3")
        try reader.backup(to: copy)
        let info = try SnippetStore.validateBackup(at: copy)
        #expect(info.snippets == info.folders, "backup \(n): \(info)")
        #expect(integrityOK(copy))
    }
    stop.signal()
    writerDone.wait()
    #expect(writerError.withLock { $0 } == nil)
}

@Test func restoreRejectsCorruptNewerAndTruncatedBackupsWithoutTouchingLiveData() throws {
    let live = freshURL()
    try SnippetStore(url: live).insert(Snippet(name: "l", shortcut: ";live", content: "keep me"))
    let dir = live.deletingLastPathComponent()
    let before = try Data(contentsOf: live)
    let good = dir.appendingPathComponent("good.sqlite3")
    try populatedStore().backup(to: good)
    let bytes = try Data(contentsOf: good)

    let truncated = dir.appendingPathComponent("truncated.sqlite3")
    try bytes.prefix(bytes.count / 2).write(to: truncated)
    var damaged = bytes
    damaged.replaceSubrange(4096 * 2..<4096 * 3, with: Data(repeating: 0xEE, count: 4096))
    let corrupt = dir.appendingPathComponent("corrupt.sqlite3")
    try damaged.write(to: corrupt)
    let newer = dir.appendingPathComponent("newer.sqlite3")
    try bytes.write(to: newer)
    var db: OpaquePointer?
    sqlite3_open(newer.path, &db); sqlite3_exec(db, "PRAGMA user_version = 4", nil, nil, nil); sqlite3_close(db)

    for bad in [truncated, corrupt, newer] {
        #expect(throws: StoreError.self, "\(bad.lastPathComponent)") { try SnippetStore.restore(from: bad, to: live) }
    }
    #expect(try Data(contentsOf: live) == before)
    let leftovers = try FileManager.default.contentsOfDirectory(atPath: dir.path).filter { $0.contains("before-restore") || $0.hasPrefix(".") }
    #expect(leftovers.isEmpty, "\(leftovers)")
    #expect(try SnippetStore(url: live).all().map(\.content) == ["keep me"])
}

// MARK: D-3: backup targets

/// A backup never lands in its source database's folder: not as a new file, and not over the database or a lock file
/// there (DatabaseMaintenanceLock: never unlinked while held), even with replacement confirmed.
@Test func backupIntoTheSourceDatabaseFolderIsRefused() throws {
    let url = freshURL()
    let store = try SnippetStore(url: url)
    try store.insert(Snippet(name: "a", shortcut: ";a", content: "a"))
    let dir = url.deletingLastPathComponent()
    let lock = DatabaseMaintenanceLock.lockURL(forDatabase: url)
    try Data("held".utf8).write(to: lock)
    let original = try Data(contentsOf: url)
    // Spelled differently: case and a `..` detour resolve to the same folder.
    let detour = dir.appendingPathComponent("sub/../NEW.sqlite3")
    try FileManager.default.createDirectory(at: dir.appendingPathComponent("sub"), withIntermediateDirectories: true)
    let upper = URL(fileURLWithPath: dir.path.uppercased()).appendingPathComponent("agent.lock")
    for (target, replacing) in [(dir.appendingPathComponent("new.sqlite3"), false), (dir.appendingPathComponent("new.sqlite3"), true),
                                (lock, true), (upper, true), (detour, true), (url, true)] {
        #expect(throws: StoreError.self, "\(target.path)") { try store.backup(to: target, replacingExisting: replacing) }
    }
    #expect(try Data(contentsOf: lock) == Data("held".utf8))
    #expect(try Data(contentsOf: url) == original)
    #expect(try FileManager.default.contentsOfDirectory(atPath: dir.path).sorted() == [DatabaseMaintenanceLock.fileName, "keyloom.sqlite3", "sub"])
}

/// The real data folder is refused too (e.g. the real database while the app runs isolated); home injected.
@Test func backupTargetInTheRealDataFolderIsRefused() throws {
    let home = freshURL().deletingLastPathComponent()
    let support = TestIsolation.supportDirectory(home: home)
    try FileManager.default.createDirectory(at: support, withIntermediateDirectories: true)
    let source = freshURL()
    try FileManager.default.createDirectory(at: source.deletingLastPathComponent(), withIntermediateDirectories: true)
    let elsewhere = freshURL()
    try FileManager.default.createDirectory(at: elsewhere.deletingLastPathComponent(), withIntermediateDirectories: true)
    for name in ["keyloom.sqlite3", "agent.lock", DatabaseMaintenanceLock.fileName, "backup.sqlite3"] {
        #expect(SnippetStore.backupTargetProblem(support.appendingPathComponent(name), source: source, home: home) != nil)
        let alias = URL(fileURLWithPath: support.path.uppercased()).appendingPathComponent(name)
        #expect(SnippetStore.backupTargetProblem(alias, source: source, home: home) != nil)
    }
    // Not yet created: compared by its standardized path.
    let otherHome = freshURL().deletingLastPathComponent()
    #expect(SnippetStore.backupTargetProblem(TestIsolation.supportDirectory(home: otherHome).appendingPathComponent("b.sqlite3"),
                                             source: source, home: otherHome) != nil)
    #expect(SnippetStore.backupTargetProblem(elsewhere, source: source, home: home) == nil)
    #expect(SnippetStore.backupTargetProblem(support.appendingPathComponent("sub/b.sqlite3"), source: source, home: home) == nil)
}

@Test func backupToAnUnrelatedFolderStillWorksWithAndWithoutReplacement() throws {
    let store = try SnippetStore(url: freshURL())
    try store.insert(Snippet(name: "a", shortcut: ";a", content: "a"))
    let target = freshURL()
    try FileManager.default.createDirectory(at: target.deletingLastPathComponent(), withIntermediateDirectories: true)
    try store.backup(to: target)
    #expect(throws: StoreError.self) { try store.backup(to: target) }
    try store.insert(Snippet(name: "b", shortcut: ";b", content: "b"))
    try store.backup(to: target, replacingExisting: true)
    #expect(try SnippetStore.validateBackup(at: target).snippets == 2)
}

// MARK: 10. corruption recovery

@Test func salvageRecoversSnippetsFoldersVariablesAndCountersFromADamagedV3Database() throws {
    let url = freshURL()
    let store = try SnippetStore(url: url)
    _ = try store.createFolder("Empty folder")
    try store.importSnippets((0..<300).map { Snippet(name: "n", shortcut: String(format: ";s%04d", $0), content: String(format: "row%04d", $0) + String(repeating: "x", count: 200),
                                                     folder: $0 % 2 == 0 ? "Even" : nil) })
    try store.setVariable("client", to: "ACME")
    try store.setVariableFlags(name: "client", synced: true, sensitive: false)
    try store.setVariable("token", to: "s3cr3t")
    try store.setVariableFlags(name: "token", synced: false, sensitive: true)
    try store.setCounter("invoice", to: 1041)
    store.close()

    // Damage the table leaf page holding row 150's content (not an index page; other tables untouched).
    var bytes = try Data(contentsOf: url)
    let page = 4096
    let hit = try #require(bytes.range(of: Data("row0150".utf8))).lowerBound
    let start = hit / page * page
    #expect(start > page) // not the header page
    bytes.replaceSubrange(start..<(start + page), with: Data(repeating: 0xFF, count: page))
    try bytes.write(to: url)
    #expect(throws: StoreError.self) { try SnippetStore(url: url) }

    let saved = SnippetStore.salvage(from: url)
    #expect(saved.count > 250 && saved.count < 300)
    #expect(saved.filter { $0.folder == "Even" }.count > 100)
    let extras = SnippetStore.salvageExtras(from: url)
    #expect(extras.folders.contains("Empty folder") && extras.folders.contains("Even"))
    #expect(extras.counters["invoice"] == 1041)
    #expect(extras.variables.contains(VariableEntry(name: "client", value: "ACME", synced: true, sensitive: false)))
    #expect(extras.variables.contains(VariableEntry(name: "token", value: "s3cr3t", synced: false, sensitive: true)))

    // What `doctor --repair` does: a fresh database plus everything readable.
    let fresh = try SnippetStore(url: freshURL())
    let report = try fresh.adoptSalvage(snippets: saved, extras: extras)
    #expect(report.snippets == saved.count)
    #expect(try fresh.folders().map(\.name).sorted() == ["Empty folder", "Even"])
    #expect(try fresh.counterValue("invoice") == 1041)
    #expect(try fresh.variableEntries().count == 2)
}

// MARK: 11. counters

@Test func countersAreAtomicAcrossConnectionsRollBackAndNeverJournal() throws {
    let url = freshURL()
    let setup = try SnippetStore(url: url)
    let seqBefore = try setup.latestLocalSequence()
    let results = OSAllocatedUnfairLock(initialState: (values: [Int](), errors: [String]()))
    DispatchQueue.concurrentPerform(iterations: 8) { worker in
        do {
            let s = try SnippetStore(url: url, checkIntegrity: false)
            for i in 0..<50 {
                try s.beginTransaction()
                let v = try s.reserveCounter("invoice")
                if i % 5 == 4 { s.rollback(); continue } // failed expansion: number not consumed
                try s.commit()
                results.withLock { $0.values.append(v) }
            }
        } catch { results.withLock { $0.errors.append("\(worker): \(error)") } }
    }
    let (values, errors) = results.withLock { ($0.values, $0.errors) }
    #expect(errors.isEmpty, "\(errors)")
    #expect(values.count == 8 * 40 && Set(values).count == values.count)    // never repeats
    #expect(Set(values) == Set(1...(8 * 40)))                              // rollbacks leave no holes
    #expect(try setup.counterValue("invoice") == 8 * 40)
    #expect(try setup.latestLocalSequence() == seqBefore)                   // never journaled for sync

    // Import only ever moves a counter up.
    let archive = SnippetArchive(snippets: [], counters: ["invoice": 5, "ticket": 9])
    try setup.importArchive(archive, includeCounters: true)
    #expect(try setup.counterValue("invoice") == 320 && setup.counterValue("ticket") == 9)
    try setup.importArchive(SnippetArchive(snippets: [], counters: ["invoice": 999]), includeCounters: true)
    #expect(try setup.counterValue("invoice") == 999)
    try setup.importArchive(SnippetArchive(snippets: [], counters: ["invoice": 1]), includeCounters: false)
    #expect(try setup.counterValue("invoice") == 999)
}

// MARK: baseHash rule (P0 regression, unit level)

@Test func collidingBaseRevisionWithAnotherBaseHashIsAConflict() throws {
    let store = try SnippetStore(url: freshURL())
    let enc = JSONEncoder(); enc.dateEncodingStrategy = .millisecondsSince1970
    let s = Snippet(name: "n", shortcut: ";c", content: "base")
    func record(_ content: String, _ rev: Int, base: Int?, hash: String?) throws -> SyncRecord {
        var x = s; x.content = content; x.revision = rev
        return SyncRecord(kind: .snippet, id: s.id.uuidString, revision: rev, modifiedAt: Date(), deviceID: "peer", deleted: false,
                          payload: try enc.encode(x), baseRevision: base, baseHash: hash)
    }
    #expect(try store.applyRemote(try record("ours at 3", 3, base: nil, hash: nil)) == .applied) // L = S = 3
    // A different lineage's revision 3 as base: conflict, not overwrite.
    let other = try record("someone else's 3", 3, base: nil, hash: nil)
    let otherHash = try SnippetStore.contentHash(other)
    guard case .conflict = try store.applyRemote(try record("built on theirs", 4, base: 3, hash: otherHash)) else {
        Issue.record("colliding base applied"); return
    }
    #expect(try store.find(";c")?.content == "ours at 3")
    let oursHash = try SnippetStore.contentHash(try record("ours at 3", 3, base: nil, hash: nil))
    #expect(try store.applyRemote(try record("built on ours", 4, base: 3, hash: "\(otherHash),\(oursHash)")) == .applied)
    // Unpushed local edits (L != S) are never replaced by a colliding base either.
    var live = try #require(try store.find(";c")); live.content = "unpushed"; try store.update(live) // L = 5, S = 4
    guard case .conflict = try store.applyRemote(try record("their 6", 6, base: 5, hash: otherHash)) else {
        Issue.record("unpushed edit overwritten"); return
    }
    #expect(try store.find(";c")?.content == "unpushed")
}

/// Journal rows of variables no longer syncable must not use up the batch limit: a batch of only those rows came back
/// empty and stalled every later push.
@Test func localChangesSkipsUnsyncableVariablesWithoutUsingTheLimit() throws {
    let store = try SnippetStore(url: freshURL())
    for i in 0..<3 {
        try store.setVariable("v\(i)", to: "x", synced: true, sensitive: false)
        try store.setVariableFlags(name: "v\(i)", synced: false, sensitive: false)
    }
    try store.insert(Snippet(name: "t", shortcut: ";t", content: "body"))
    let changes = try store.localChanges(after: 0, limit: 1)
    #expect(changes.map(\.record.kind) == [.snippet])
    #expect(try store.localChanges(after: try #require(changes.last).sequence, limit: 1).isEmpty)
}
