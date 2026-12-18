import Foundation
import SQLite3
import Testing
@testable import KeyloomCore
@testable import KeyloomStorage

private func tempDB() -> URL {
    FileManager.default.temporaryDirectory.appendingPathComponent("keyloom-tests-\(UUID().uuidString)").appendingPathComponent("keyloom.sqlite3")
}

private func snip(_ shortcut: String, _ content: String = "body", trigger: Trigger = .immediate) -> Snippet {
    Snippet(name: "n \(shortcut)", shortcut: shortcut, content: content, trigger: trigger)
}

private func logCount(_ store: SnippetStore) throws -> Int64 { try store.latestLocalSequence() }

/// A remote snippet record as another device would send it.
/// `base` defaults to the previous revision: an ordinary edit by a peer that had synced the version before.
private func remoteSnippet(_ s: Snippet, revision: Int, deleted: Bool = false, device: String = "peer", base: Int?? = .none) throws -> SyncRecord {
    var s = s; s.revision = revision
    let payload = deleted ? nil : try SnippetStore.payloadEncoder().encode(SnippetStore.SnippetPayload(snippet: s, folderID: s.folderID))
    return SyncRecord(kind: .snippet, id: s.id.uuidString, revision: revision, modifiedAt: Date(), deviceID: device, deleted: deleted, payload: payload,
                      baseRevision: base ?? (revision > 1 ? revision - 1 : nil))
}

// MARK: migration

@Test func migrationFromV2KeepsAllDataAndSeedsTheSyncLog() throws {
    let url = tempDB()
    try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
    var db: OpaquePointer?
    #expect(sqlite3_open(url.path, &db) == SQLITE_OK)
    let v2 = """
        CREATE TABLE snippets (id TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL, shortcut TEXT NOT NULL, content TEXT NOT NULL,
          description TEXT, folder TEXT, trigger TEXT NOT NULL DEFAULT 'immediate' CHECK (trigger IN ('immediate','delimiter')),
          enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0,1)), created_at INTEGER NOT NULL, modified_at INTEGER NOT NULL,
          revision INTEGER NOT NULL DEFAULT 1, device_id TEXT NOT NULL, deleted INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0,1)),
          folder_id TEXT, is_template INTEGER NOT NULL DEFAULT 0 CHECK (is_template IN (0,1))) STRICT;
        CREATE UNIQUE INDEX snippets_live_shortcut ON snippets(shortcut) WHERE deleted = 0;
        CREATE INDEX snippets_live_folder_id ON snippets(folder_id) WHERE deleted = 0;
        CREATE TABLE meta (key TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL) STRICT;
        INSERT INTO meta VALUES ('device_id', 'dev');
        CREATE TABLE folders (id TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL, created_at INTEGER NOT NULL, modified_at INTEGER NOT NULL,
          revision INTEGER NOT NULL DEFAULT 1, device_id TEXT NOT NULL, deleted INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0,1))) STRICT;
        CREATE UNIQUE INDEX folders_live_name ON folders(name COLLATE NOCASE) WHERE deleted = 0;
        CREATE TABLE counters (name TEXT PRIMARY KEY NOT NULL, value INTEGER NOT NULL, modified_at INTEGER NOT NULL) STRICT;
        CREATE TABLE variables (name TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL, modified_at INTEGER NOT NULL) STRICT;
        INSERT INTO folders VALUES ('AAAAAAAA-AAAA-AAAA-AAAA-AAAAAAAAAAAA', 'Work', 1, 1, 3, 'dev', 0);
        INSERT INTO snippets (id, name, shortcut, content, created_at, modified_at, revision, device_id, folder_id, is_template) VALUES
          ('11111111-1111-1111-1111-111111111111', 'A', '/a', 'alpha', 1, 2, 4, 'dev', 'AAAAAAAA-AAAA-AAAA-AAAA-AAAAAAAAAAAA', 0),
          ('22222222-2222-2222-2222-222222222222', 'T', '/t', 'Hi {var:name}', 1, 1, 1, 'dev', NULL, 1);
        INSERT INTO counters VALUES ('invoice', 41, 1);
        INSERT INTO variables VALUES ('name', 'Anu', 1);
        PRAGMA user_version = 2;
        """
    #expect(sqlite3_exec(db, v2, nil, nil, nil) == SQLITE_OK)
    sqlite3_close(db)

    let store = try SnippetStore(url: url)
    #expect(try store.currentSchemaVersion() == 3)
    let all = try store.all()
    #expect(all.map(\.content) == ["alpha", "Hi {var:name}"])
    #expect(all[0].revision == 4 && all[0].folder == "Work" && all[1].isTemplate)
    #expect(try store.counterValue("invoice") == 41)
    #expect(try store.variableEntries() == [VariableEntry(name: "name", value: "Anu", synced: false, sensitive: false)])
    #expect(try store.peers().isEmpty && store.conflicts().isEmpty)
    // the default exclusions are seeded once on migration too
    #expect(try Set(store.excludedApps().map(\.bundleID)) == Set(SnippetStore.defaultExcludedApps.map(\.bundleID)))
    // existing folders and snippets are queued for the first sync, folders first; local-only variables aren't
    let changes = try store.localChanges(after: 0, limit: 100)
    #expect(changes.map(\.record.kind) == [.folder, .snippet, .snippet])
    #expect(changes[1].record.revision == 4)
}

// MARK: triggers

@Test func localChangesAreJournaledAndAppliedRemoteChangesAreNot() throws {
    let store = try SnippetStore(url: tempDB())
    #expect(try logCount(store) == 0)
    let a = snip("/a")
    try store.insert(a)
    var edited = try #require(try store.find("/a")); edited.content = "v2"
    try store.update(edited)
    try store.setVariable("local", to: "x")                       // local-only variable: not journaled
    let afterLocal = try logCount(store)
    #expect(afterLocal == 2)
    let changes = try store.localChanges(after: 0, limit: 10)
    #expect(changes.count == 1 && changes[0].record.revision == 2) // latest state per record
    #expect(changes[0].sequence == afterLocal)

    let b = snip("/b")
    #expect(try store.applyRemote(try remoteSnippet(b, revision: 1)) == .applied)
    #expect(try store.find("/b")?.content == "body")
    #expect(try logCount(store) == afterLocal)                      // no echo
    #expect(try store.counts().live == 2)

    try store.setVariable("shared", to: "1")
    try store.setVariableFlags(name: "shared", synced: true, sensitive: false)
    let v = try store.localChanges(after: afterLocal, limit: 10)
    #expect(v.map(\.record.kind) == [.variable] && v[0].record.id == "shared")
    try store.setVariable("shared", to: nil)                        // synced: tombstone
    #expect(try store.variables()["shared"] == nil)
    #expect(try store.localChanges(after: afterLocal, limit: 10).last?.record.deleted == true)
}

// MARK: applyRemote matrix

@Test func applyRemoteFollowsTheRevisionRules() throws {
    let store = try SnippetStore(url: tempDB())
    let s = snip("/s", "one")
    #expect(try store.applyRemote(try remoteSnippet(s, revision: 1)) == .applied)
    #expect(try store.applyRemote(try remoteSnippet(s, revision: 1)) == .unchanged)       // re-delivery

    var two = s; two.content = "two"
    #expect(try store.applyRemote(try remoteSnippet(two, revision: 2)) == .applied)       // local unchanged, remote newer
    #expect(try store.find("/s")?.content == "two" && store.find("/s")?.revision == 2)
    #expect(try store.applyRemote(try remoteSnippet(s, revision: 1)) == .olderIgnored)    // stale
    #expect(try store.find("/s")?.content == "two")

    // both changed: local kept, remote stored as a conflict (deduplicated)
    var local = try #require(try store.find("/s")); local.content = "local edit"
    try store.update(local)                                                                 // revision 3, unsynced
    var remote3 = s; remote3.content = "remote edit"
    let r = try store.applyRemote(try remoteSnippet(remote3, revision: 3))
    guard case .conflict(let id) = r else { Issue.record("expected conflict, got \(r)"); return }
    #expect(try store.applyRemote(try remoteSnippet(remote3, revision: 3)) == .conflict(id))
    #expect(try store.find("/s")?.content == "local edit")
    let c = try #require(try store.conflicts().first)
    #expect(c.id == id && c.local?.revision == 3 && c.remote.revision == 3)
    #expect(try store.conflicts().count == 1)

    // same content with a higher remote revision: unchanged, local revision catches up (silently)
    let seq = try store.latestLocalSequence()
    var same = try #require(try store.find("/s"))
    #expect(try store.applyRemote(try remoteSnippet(same, revision: 7)) == .unchanged)
    #expect(try store.find("/s")?.revision == 7 && (try store.latestLocalSequence()) == seq)
    same = try #require(try store.find("/s"))

    // tombstone from a peer, local unchanged since sync
    #expect(try store.applyRemote(try remoteSnippet(same, revision: 8, deleted: true)) == .applied)
    #expect(try store.find("/s") == nil)
    #expect(try store.applyRemote(try remoteSnippet(two, revision: 5)) == .olderIgnored)  // no resurrection

    // tombstone for a record never seen: stored, so an older live copy can't appear later
    let ghost = snip("/ghost")
    #expect(try store.applyRemote(try remoteSnippet(ghost, revision: 2, deleted: true)) == .applied)
    #expect(try store.applyRemote(try remoteSnippet(ghost, revision: 1)) == .olderIgnored)
    #expect(try store.find("/ghost") == nil)
}

@Test func localChangeMarkedSyncedThenRemoteNewerApplies() throws {
    let store = try SnippetStore(url: tempDB())
    try store.insert(snip("/m", "mine"))
    let out = try #require(try store.localChanges(after: 0, limit: 10).first?.record)
    try store.markSynced(out)
    var next = try #require(try store.find("/m")); next.content = "peer"
    #expect(try store.applyRemote(try remoteSnippet(next, revision: 2)) == .applied)
    #expect(try store.find("/m")?.content == "peer")
}

@Test func remoteShortcutClashBecomesAConflictNotAnOverwrite() throws {
    let store = try SnippetStore(url: tempDB())
    try store.insert(snip("/email"))
    let r1 = try store.applyRemote(try remoteSnippet(snip("/email", "theirs"), revision: 1))  // duplicate shortcut
    let r2 = try store.applyRemote(try remoteSnippet(snip("/e", "x"), revision: 1))           // fires inside /email
    guard case .conflict = r1, case .conflict = r2 else { Issue.record("expected conflicts: \(r1) \(r2)"); return }
    #expect(try store.all().map(\.content) == ["body"])
    #expect(try store.conflicts().count == 2)
    // invalid payloads are rejected outright
    #expect(throws: StoreError.self) { try store.applyRemote(try remoteSnippet(snip("bad shortcut"), revision: 1)) }
    #expect(throws: StoreError.self) {
        try store.applyRemote(SyncRecord(kind: .snippet, id: UUID().uuidString, revision: 1, modifiedAt: Date(), deviceID: "p", deleted: false, payload: nil))
    }
}

@Test func foldersAndVariablesSync() throws {
    let store = try SnippetStore(url: tempDB())
    let fid = UUID()
    let e = SnippetStore.payloadEncoder()
    let folder = SyncRecord(kind: .folder, id: fid.uuidString, revision: 1, modifiedAt: Date(), deviceID: "p", deleted: false,
                            payload: try e.encode(SnippetStore.FolderPayload(id: fid, name: "Shared", createdAt: Date(), modifiedAt: Date(), revision: 1)))
    #expect(try store.applyRemote(folder) == .applied)
    var s = snip("/f"); s.folderID = fid
    #expect(try store.applyRemote(try remoteSnippet(s, revision: 1)) == .applied)
    #expect(try store.find("/f")?.folder == "Shared")
    var tomb = folder; tomb.revision = 2; tomb.deleted = true; tomb.payload = nil; tomb.baseRevision = 1
    #expect(try store.applyRemote(tomb) == .applied)
    #expect(try store.folders().isEmpty && store.find("/f")?.folderID == nil && store.find("/f")?.revision == 1)

    // a clashing folder name is a conflict
    _ = try store.createFolder("Mine")
    let other = UUID()
    let clash = SyncRecord(kind: .folder, id: other.uuidString, revision: 1, modifiedAt: Date(), deviceID: "p", deleted: false,
                           payload: try e.encode(SnippetStore.FolderPayload(id: other, name: "mine", createdAt: Date(), modifiedAt: Date(), revision: 1)))
    guard case .conflict = try store.applyRemote(clash) else { Issue.record("expected folder conflict"); return }

    let v = SyncRecord(kind: .variable, id: "token", revision: 1, modifiedAt: Date(), deviceID: "p", deleted: false,
                       payload: try e.encode(SnippetStore.VariablePayload(name: "token", value: "s3cret", sensitive: true)))
    #expect(try store.applyRemote(v) == .applied)
    #expect(try store.variableEntries().first { $0.name == "token" } == VariableEntry(name: "token", value: "s3cret", synced: true, sensitive: true))
}

// MARK: conflict resolution

private func makeConflict(_ store: SnippetStore) throws -> (UUID, Snippet) {
    let s = snip("/c", "base")
    _ = try store.applyRemote(try remoteSnippet(s, revision: 1))
    var local = try #require(try store.find("/c")); local.content = "local"
    try store.update(local)
    var remote = s; remote.content = "remote"
    guard case .conflict(let id) = try store.applyRemote(try remoteSnippet(remote, revision: 2)) else { throw StoreError.invalid("no conflict") }
    return (id, s)
}

@Test func resolveKeepLocalReSendsLocalAboveRemote() throws {
    let store = try SnippetStore(url: tempDB())
    let (id, s) = try makeConflict(store)
    let seq = try store.latestLocalSequence()
    try store.resolveConflict(id, resolution: .keepLocal)
    #expect(try store.conflicts().isEmpty)
    #expect(try store.find("/c")?.content == "local" && store.find("/c")?.revision == 3)
    let sent = try store.localChanges(after: seq, limit: 10)
    #expect(sent.count == 1 && sent[0].record.revision == 3)
    var remote = s; remote.content = "remote"
    #expect(try store.applyRemote(try remoteSnippet(remote, revision: 2)) == .olderIgnored)   // resolved re-delivery
    #expect(throws: StoreError.self) { try store.resolveConflict(id, resolution: .keepLocal) }
}

@Test func resolveKeepRemoteWritesRemoteAsNewEdit() throws {
    let store = try SnippetStore(url: tempDB())
    let (id, _) = try makeConflict(store)
    try store.resolveConflict(id, resolution: .keepRemote)
    #expect(try store.find("/c")?.content == "remote" && store.find("/c")?.revision == 3)
    #expect(try store.localChanges(after: 0, limit: 10).last?.record.revision == 3)
}

@Test func resolveKeepBothAddsADisabledConflictCopy() throws {
    let store = try SnippetStore(url: tempDB())
    let (id, _) = try makeConflict(store)
    try store.resolveConflict(id, resolution: .keepBoth)
    let all = try store.all()
    #expect(all.count == 2)
    #expect(try store.find("/c")?.content == "local")
    let copy = try #require(all.first { $0.shortcut != "/c" })
    #expect(copy.content == "remote" && !copy.enabled && copy.shortcut.hasPrefix("conflict-") && copy.name.hasSuffix("(conflict copy)"))
    #expect(SnippetRules.conflicts(in: all.map { ($0.shortcut, $0.trigger) }).isEmpty)
}

@Test func keepRemoteRefusesAClashingShortcut() throws {
    let store = try SnippetStore(url: tempDB())
    try store.insert(snip("/dup"))
    guard case .conflict(let id) = try store.applyRemote(try remoteSnippet(snip("/dup", "theirs"), revision: 1)) else {
        Issue.record("expected conflict"); return
    }
    #expect(throws: StoreError.self) { try store.resolveConflict(id, resolution: .keepRemote) }
    try store.resolveConflict(id, resolution: .keepBoth)                                 // safe: new id + free shortcut
    #expect(try store.all().count == 2 && store.conflicts().isEmpty)
}

// MARK: peers

@Test func peersAreUpsertedAndRemovedWithoutLosingTheirSequence() throws {
    let store = try SnippetStore(url: tempDB())
    try store.upsertPeer(SyncPeer(deviceID: "d1", name: "Laptop", lastSequence: 5, lastSeen: Date(timeIntervalSince1970: 1000), removed: false))
    try store.upsertPeer(SyncPeer(deviceID: "d1", name: "MacBook", lastSequence: 3, lastSeen: nil, removed: false))   // never backwards
    #expect(try store.peers() == [SyncPeer(deviceID: "d1", name: "MacBook", lastSequence: 5, lastSeen: nil, removed: false)])
    try store.removePeer("d1")
    #expect(try store.peers().first?.removed == true && store.peers().first?.lastSequence == 5)
    #expect(throws: StoreError.self) { try store.removePeer("missing") }
    #expect(!store.syncDeviceID.isEmpty)
    try store.setSyncDeviceName("  Office Mac ")
    #expect(try store.syncDeviceName() == "Office Mac")
}

// MARK: backup and restore

@Test func backupValidateAndRestoreKeepTheOriginal() throws {
    let url = tempDB()
    let store = try SnippetStore(url: url)
    try store.insert(snip("/one"))
    _ = try store.createFolder("Empty")
    let backup = url.deletingLastPathComponent().appendingPathComponent("backups/backup.sqlite3") // never next to the source
    try FileManager.default.createDirectory(at: backup.deletingLastPathComponent(), withIntermediateDirectories: true)
    try store.backup(to: backup)
    #expect(throws: StoreError.self) { try store.backup(to: backup) }                     // never overwrites
    #expect(try FileManager.default.attributesOfItem(atPath: backup.path)[.posixPermissions] as? Int == 0o600)
    let info = try SnippetStore.validateBackup(at: backup)
    #expect(info.snippets == 1 && info.folders == 1 && info.schema == SnippetStore.schemaVersion)

    try store.insert(snip("/two"))
    store.close()
    let kept = try SnippetStore.restore(from: backup, to: url)
    #expect(kept.lastPathComponent.hasPrefix("keyloom.sqlite3.before-restore-"))
    #expect(try SnippetStore(url: kept).all().map(\.shortcut) == ["/one", "/two"])       // original kept intact
    #expect(try SnippetStore(url: url).all().map(\.shortcut) == ["/one"])
    #expect(try FileManager.default.attributesOfItem(atPath: url.path)[.posixPermissions] as? Int == 0o600)
    let kept2 = try SnippetStore.restore(from: backup, to: url)                            // second restore: distinct name
    #expect(kept2 != kept && FileManager.default.fileExists(atPath: kept.path))
}

@Test func corruptOrForeignBackupIsRejectedWithoutTouchingTheLiveDatabase() throws {
    let url = tempDB()
    try SnippetStore(url: url).insert(snip("/live"))
    let dir = url.deletingLastPathComponent()
    let before = try Data(contentsOf: url)

    let garbage = dir.appendingPathComponent("garbage.sqlite3")
    try Data(repeating: 0x5A, count: 8192).write(to: garbage)
    #expect(throws: StoreError.self) { try SnippetStore.restore(from: garbage, to: url) }

    let foreign = dir.appendingPathComponent("foreign.sqlite3")
    var db: OpaquePointer?
    sqlite3_open(foreign.path, &db); sqlite3_exec(db, "CREATE TABLE x (y)", nil, nil, nil); sqlite3_close(db)
    #expect(throws: StoreError.self) { try SnippetStore.validateBackup(at: foreign) }      // schema 0

    let newer = dir.appendingPathComponent("newer.sqlite3")
    try SnippetStore(url: newer).close()
    sqlite3_open(newer.path, &db); sqlite3_exec(db, "PRAGMA user_version = 99", nil, nil, nil); sqlite3_close(db)
    #expect(throws: StoreError.newerSchema(found: 99, supported: SnippetStore.schemaVersion)) { try SnippetStore.restore(from: newer, to: url) }

    #expect(try Data(contentsOf: url) == before)
    let leftovers = try FileManager.default.contentsOfDirectory(atPath: dir.path).filter { $0.contains("before-restore") || $0.hasSuffix(".tmp") }
    #expect(leftovers.isEmpty)
}

// MARK: archives, variables, exclusions

@Test func selectiveExportLeavesSensitiveVariablesOutUnlessNamed() throws {
    let store = try SnippetStore(url: tempDB())
    var a = snip("/a"); a.folder = "Work"
    try store.insert(a); try store.insert(snip("/b"))
    _ = try store.createFolder("Empty")
    try store.setVariable("name", to: "Anu")
    try store.setVariable("token", to: "s3cret")
    try store.setVariableFlags(name: "token", synced: false, sensitive: true)
    try store.setCounter("invoice", to: 7)

    let id = try #require(try store.find("/a")).id
    let partial = try store.exportArchive(snippetIDs: [id], includeEmptyFolders: false, variableNames: ["name"], includeCounters: false)
    #expect(partial.snippets.map(\.shortcut) == ["/a"] && partial.folders == ["Work"])
    #expect(partial.variables == ["name": "Anu"] && partial.counters == nil && partial.metadata?.selective == true)

    let full = try store.exportArchive(snippetIDs: nil, includeEmptyFolders: true, variableNames: ["name", "token"], includeCounters: true)
    #expect(full.snippets.count == 2 && full.folders == ["Empty", "Work"])
    #expect(full.variables == ["name": "Anu", "token": "s3cret"] && full.counters == ["invoice": 7] && full.metadata?.selective == false)

    // import: variables and counters only when asked; counters never go down
    let other = try SnippetStore(url: tempDB())
    try other.setCounter("invoice", to: 10)
    let decoded = try SnippetArchive.decode(try full.encode())
    try other.importArchive(decoded)
    #expect(try other.variables().isEmpty && other.counterValue("invoice") == 10 && other.all().count == 2)
    let third = try SnippetStore(url: tempDB())
    try third.setCounter("invoice", to: 3)
    try third.importArchive(decoded, includeVariables: true, includeCounters: true, dryRun: true)
    #expect(try third.all().isEmpty && third.variables().isEmpty)
    try third.importArchive(decoded, includeVariables: true, includeCounters: true)
    #expect(try third.variables() == ["name": "Anu", "token": "s3cret"] && third.counterValue("invoice") == 7)
    #expect(throws: StoreError.self) {
        try third.importArchive(SnippetArchive(snippets: [], variables: ["1bad": "x"]), includeVariables: true)
    }
}

@Test func variableFlagsAndExcludedApps() throws {
    let store = try SnippetStore(url: tempDB())
    try store.setVariable("v", to: "1")
    try store.setVariableFlags(name: "v", synced: true, sensitive: true)
    #expect(try store.variableEntries() == [VariableEntry(name: "v", value: "1", synced: true, sensitive: true)])
    #expect(throws: StoreError.self) { try store.setVariableFlags(name: "missing", synced: true, sensitive: false) }
    try store.setVariable("v", to: nil)
    try store.setVariable("v", to: "2")                                                    // revived from tombstone
    #expect(try store.variables() == ["v": "2"])

    for app in SnippetStore.defaultExcludedApps where app.bundleID != "com.apple.keychainaccess" {
        try store.setExcluded(bundleID: app.bundleID, name: "", excluded: false)
    }
    try store.setExcluded(bundleID: "com.example.Term", name: "Terminal", excluded: true)
    try store.setExcluded(bundleID: "com.apple.keychainaccess", name: "Keychain Access", excluded: true)
    try store.setExcluded(bundleID: "com.example.Term", name: "Terminal", excluded: true)   // idempotent
    #expect(try store.excludedApps().map(\.bundleID) == ["com.apple.keychainaccess", "com.example.Term"])
    try store.setExcluded(bundleID: "com.example.Term", name: "", excluded: false)
    #expect(try store.excludedApps().map(\.name) == ["Keychain Access"])
    #expect(throws: StoreError.self) { try store.setExcluded(bundleID: "bad id", name: "x", excluded: true) }
}

// MARK: security review follow-ups

@Test func combiningMarkFloodsHitTheUTF16Caps() throws {   // S-02
    let store = try SnippetStore(url: tempDB())
    let zalgo = "a" + String(repeating: "\u{0301}", count: 100_000)                       // 1 character, 100,001 UTF-16 units
    #expect(zalgo.count == 1)
    #expect(throws: StoreError.self) { try store.insert(snip("/z", zalgo)) }
    #expect(throws: StoreError.self) { try store.setVariable("z", to: zalgo) }
    #expect(throws: StoreError.self) { try store.createFolder("f" + String(repeating: "\u{0301}", count: 1_000)) }
}

@Test func sensitiveVariablesAreNeverJournaledOrBackedUpByDefault() throws {   // S-18
    let url = tempDB()
    let store = try SnippetStore(url: url)
    try store.setVariable("key", to: "s3cret")
    try store.setVariableFlags(name: "key", synced: true, sensitive: true)
    try store.setVariable("key", to: "s3cret2")
    #expect(try store.localChanges(after: 0, limit: 10).isEmpty)
    try store.setVariableFlags(name: "key", synced: true, sensitive: false)                // opting out of sensitive queues it
    #expect(try store.localChanges(after: 0, limit: 10).map(\.record.id) == ["key"])
    try store.setVariableFlags(name: "key", synced: true, sensitive: true)
    #expect(try store.localChanges(after: 0, limit: 10).isEmpty)                            // skipped even if journaled earlier

    let backups = url.deletingLastPathComponent().appendingPathComponent("backups") // never next to the source
    try FileManager.default.createDirectory(at: backups, withIntermediateDirectories: true)
    let plain = backups.appendingPathComponent("plain.sqlite3")
    try store.backup(to: plain)
    #expect(try Data(contentsOf: plain).range(of: Data("s3cret2".utf8)) == nil)
    #expect(try SnippetStore(url: plain).variables().isEmpty)
    let full = backups.appendingPathComponent("full.sqlite3")
    try store.backup(to: full, includeSensitiveVariables: true)
    #expect(try SnippetStore(url: full).variables() == ["key": "s3cret2"])
}

@Test func deletingARecordErasesItsConflictCopies() throws {   // S-19
    let url = tempDB()
    let store = try SnippetStore(url: url)
    try store.insert(snip("/dup"))
    _ = try store.applyRemote(try remoteSnippet(snip("/other", "remote-secret-body"), revision: 1)) // applied
    let other = try #require(try store.find("/other"))
    var local = other; local.content = "local-secret-body"
    try store.update(local)
    var remote = other; remote.content = "remote-secret-2"
    guard case .conflict = try store.applyRemote(try remoteSnippet(remote, revision: 2)) else { Issue.record("expected conflict"); return }
    try store.delete(id: other.id)
    #expect(try store.conflicts().isEmpty)
    store.close()
    let bytes = try Data(contentsOf: url)
    #expect(bytes.range(of: Data("remote-secret-2".utf8)) == nil && bytes.range(of: Data("local-secret-body".utf8)) == nil)
}

@Test func syncApplyingMarkerNeverSurvives() throws {   // S-20
    let url = tempDB()
    let store = try SnippetStore(url: url)
    #expect(throws: StoreError.self) { try store.applyRemote(try remoteSnippet(snip("bad shortcut"), revision: 1)) }
    var db: OpaquePointer?
    sqlite3_open(url.path, &db)
    func marker() -> Bool {
        var st: OpaquePointer?
        sqlite3_prepare_v2(db, "SELECT 1 FROM meta WHERE key = 'sync_applying'", -1, &st, nil)
        defer { sqlite3_finalize(st) }
        return sqlite3_step(st) == SQLITE_ROW
    }
    #expect(!marker())
    sqlite3_exec(db, "INSERT INTO meta VALUES ('sync_applying', '1')", nil, nil, nil)          // left behind by a bug
    store.close()
    let reopened = try SnippetStore(url: url)
    #expect(!marker())
    try reopened.insert(snip("/after"))
    #expect(try reopened.localChanges(after: 0, limit: 10).count == 1)
    sqlite3_close(db)
}

@Test func ownerOnlyFilesAndPrivateDirectories() throws {   // S-08
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent("keyloom-tests-\(UUID().uuidString)")
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o755])
    let store = try SnippetStore(url: dir.appendingPathComponent("keyloom.sqlite3"))
    #expect(try FileManager.default.attributesOfItem(atPath: dir.path)[.posixPermissions] as? Int == 0o700)   // tightened
    store.close()

    let out = dir.appendingPathComponent("export.json")
    try OwnerOnlyFile.write(Data("one".utf8), to: out)
    try OwnerOnlyFile.write(Data("two".utf8), to: out)                                     // atomic replace
    #expect(try String(contentsOf: out, encoding: .utf8) == "two")
    #expect(try FileManager.default.attributesOfItem(atPath: out.path)[.posixPermissions] as? Int == 0o600)
    let target = dir.appendingPathComponent("target"), link = dir.appendingPathComponent("link.sqlite3")
    try Data("x".utf8).write(to: target)
    try FileManager.default.createSymbolicLink(at: link, withDestinationURL: target)
    #expect(throws: (any Error).self) { try OwnerOnlyFile.createIfNeeded(link) }          // never follows a symlink
    #expect(throws: (any Error).self) { try OwnerOnlyFile.ensurePrivateDirectory(URL(fileURLWithPath: "/usr")) }
}

// MARK: baseRevision (concurrent edits)

/// A snippet both sides have synced at revision 1, then edited locally to revision 2 (S = 1, L = 2).
private func editedSinceSync(_ store: SnippetStore) throws -> Snippet {
    let s = snip("/k", "base")
    #expect(try store.applyRemote(try remoteSnippet(s, revision: 1)) == .applied)
    var local = try #require(try store.find("/k")); local.content = "local"
    try store.update(local)
    return s
}

private func based(_ r: SyncRecord, _ base: Int?) -> SyncRecord { var r = r; r.baseRevision = base; return r }

@Test func concurrentEditWithHigherRemoteRevisionIsAConflict() throws {
    let store = try SnippetStore(url: tempDB())
    let s = try editedSinceSync(store)
    var remote = s; remote.content = "remote"
    // remote edited twice from 1 (revision 3, base 1) while we edited once (revision 2): never a silent overwrite
    let r = try store.applyRemote(based(try remoteSnippet(remote, revision: 3), 1))
    guard case .conflict(let id) = r else { Issue.record("expected conflict, got \(r)"); return }
    #expect(try store.find("/k")?.content == "local")
    #expect(try store.applyRemote(based(try remoteSnippet(remote, revision: 3), 1)) == .conflict(id))   // one row only
    #expect(try store.conflicts().count == 1)
}

@Test func remoteBuiltOnOurRevisionIsApplied() throws {
    let store = try SnippetStore(url: tempDB())
    let s = try editedSinceSync(store)
    var remote = s; remote.content = "remote saw local"
    #expect(try store.applyRemote(based(try remoteSnippet(remote, revision: 3), 2)) == .applied)
    #expect(try store.find("/k")?.content == "remote saw local" && store.find("/k")?.revision == 3)
    // and a tombstone built on our version deletes
    let current = try #require(try store.find("/k"))
    var mine = current; mine.content = "again"; try store.update(mine)                       // L = 4, S = 3
    #expect(try store.applyRemote(based(try remoteSnippet(current, revision: 5, deleted: true), 4)) == .applied)
    #expect(try store.find("/k") == nil)
}

@Test func oldClientWithoutBaseRevisionGetsAConflictWhenLocalChanged() throws {
    let store = try SnippetStore(url: tempDB())
    let s = try editedSinceSync(store)
    var remote = s; remote.content = "old client"
    guard case .conflict = try store.applyRemote(try remoteSnippet(remote, revision: 5)) else { Issue.record("expected conflict"); return }
    #expect(try store.applyRemote(based(try remoteSnippet(remote, revision: 1, deleted: true), nil)) == .olderIgnored)  // ≤ S
    // tombstone not built on our version: conflict too
    guard case .conflict = try store.applyRemote(based(try remoteSnippet(s, revision: 4, deleted: true), 1)) else {
        Issue.record("expected tombstone conflict"); return
    }
    #expect(try store.find("/k")?.content == "local")
}

@Test func sameRevisionDifferentContentConflictsEvenAfterMarkSynced() throws {
    let store = try SnippetStore(url: tempDB())
    try store.insert(snip("/q", "mine"))
    let out = try #require(try store.localChanges(after: 0, limit: 10).first)
    #expect(out.record.baseRevision == nil)
    try store.markSynced(out.record)
    var theirs = try #require(try store.find("/q")); theirs.content = "theirs"
    guard case .conflict = try store.applyRemote(try remoteSnippet(theirs, revision: 1)) else { Issue.record("expected conflict"); return }
    // markSynced never moves backwards; localChanges reports S as the base
    var edit = try #require(try store.find("/q")); edit.content = "mine 2"; try store.update(edit)
    try store.markSynced(out.record)
    let next = try #require(try store.localChanges(after: out.sequence, limit: 10).first)
    #expect(next.record.baseRevision == 1 && next.record.revision == 2)
    #expect(try store.latestLocalSequence() >= next.sequence)
}

@Test func localChangesCoverEveryLocalRecordInOrderWithTombstones() throws {
    let store = try SnippetStore(url: tempDB())
    try store.insert(snip("/1")); try store.insert(snip("/2")); try store.insert(snip("/3"))
    try store.delete(id: try #require(try store.find("/2")).id)
    let all = try store.localChanges(after: 0, limit: 100)
    #expect(all.count == 3 && all.map(\.sequence) == all.map(\.sequence).sorted())
    #expect(all.filter(\.record.deleted).count == 1 && all.last?.record.deleted == true)
    let page = try store.localChanges(after: 0, limit: 2)
    #expect(page.count == 2)
    #expect(try store.localChanges(after: page[1].sequence, limit: 10).count == 1)
    #expect(SnippetStore.isValidDeviceID(store.syncDeviceID) && store.syncDeviceID.count == 32)
    #expect(!SnippetStore.isValidDeviceID("has space") && !SnippetStore.isValidDeviceID(String(repeating: "a", count: 65)))
    // removed peers stay removed and are listed
    try store.upsertPeer(SyncPeer(deviceID: "d-1", name: "A", lastSequence: 1, lastSeen: nil, removed: false))
    try store.removePeer("d-1")
    try store.upsertPeer(SyncPeer(deviceID: "d-1", name: "A2", lastSequence: 2, lastSeen: nil, removed: false))
    #expect(try store.peers() == [SyncPeer(deviceID: "d-1", name: "A2", lastSequence: 2, lastSeen: nil, removed: true)])
}

@Test func unchangedLocalCopyStillConflictsWithAnEditThatNeverSawIt() throws {
    let store = try SnippetStore(url: tempDB())
    let s = snip("/u", "v1")
    _ = try store.applyRemote(try remoteSnippet(s, revision: 1))
    var v2 = s; v2.content = "v2 from device A"
    #expect(try store.applyRemote(try remoteSnippet(v2, revision: 2)) == .applied)                // L = S = 2
    var c = s; c.content = "device C edited from 1"
    guard case .conflict = try store.applyRemote(based(try remoteSnippet(c, revision: 3), 1)) else { Issue.record("base < L must conflict"); return }
    guard case .conflict = try store.applyRemote(based(try remoteSnippet(c, revision: 4), nil)) else { Issue.record("nil base must conflict"); return }
    #expect(try store.find("/u")?.content == "v2 from device A")
    var later = s; later.content = "built on 3, which we missed"
    #expect(try store.applyRemote(based(try remoteSnippet(later, revision: 5), 3)) == .applied)    // base > L: saw our version
    #expect(try store.find("/u")?.content == "built on 3, which we missed")
}

/// I-6: keep-remote on a record with no local row stores both hashes ("old,remote") at the remote revision. A later
/// edit built on that tombstone (baseHash = the tombstone's hash) must apply, not become a spurious conflict.
@Test func keepRemoteOfADeletedRecordThenAnEditOnItAppliesWithoutAConflict() throws {
    let store = try SnippetStore(url: tempDB())
    let s = snip("/g", "base")
    #expect(try store.applyRemote(try remoteSnippet(s, revision: 1)) == .applied)               // S = 1
    var local = try #require(try store.find("/g")); local.content = "local"
    try store.update(local)                                                                      // L = 2
    let tombstone = try remoteSnippet(s, revision: 3, deleted: true, base: 1)
    guard case .conflict(let id) = try store.applyRemote(tombstone) else { Issue.record("expected a conflict"); return }
    try store.exec("DELETE FROM snippets WHERE id = '\(s.id.uuidString)'")                      // no local row left
    try store.resolveConflict(id, resolution: .keepRemote)
    #expect(try store.syncState(.snippet, s.id.uuidString)?.hash.contains(",") == true)         // both sides acknowledged
    var revived = s; revived.content = "revived"
    var edit = try remoteSnippet(revived, revision: 4, base: 3)
    edit.baseHash = try SnippetStore.contentHash(tombstone)
    #expect(try store.applyRemote(edit) == .applied)
    #expect(try store.conflicts().isEmpty && store.find("/g")?.content == "revived")
}
