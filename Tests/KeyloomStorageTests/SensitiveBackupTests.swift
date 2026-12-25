import Foundation
import SQLite3
import Testing
@testable import KeyloomCore
@testable import KeyloomStorage

// SA3-2: a backup without sensitive variables must hold no trace of their values, including sync conflict copies and
// synced hashes, even when the variable became sensitive after the conflict was recorded. Temp directories only.

private func tempDB() -> URL {
    FileManager.default.temporaryDirectory.appendingPathComponent("keyloom-sb-\(UUID().uuidString)").appendingPathComponent("keyloom.sqlite3")
}

/// A backup path in its own folder (never next to the source).
private func backupURL() throws -> URL {
    let url = tempDB()
    try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
    return url
}

private func remoteVariable(_ name: String, _ value: String, revision: Int) throws -> SyncRecord {
    SyncRecord(kind: .variable, id: name, revision: revision, modifiedAt: Date(), deviceID: "peer", deleted: false,
               payload: try SnippetStore.payloadEncoder().encode(SnippetStore.VariablePayload(name: name, value: value, sensitive: false)),
               baseRevision: revision > 1 ? revision - 1 : nil)
}

/// Synced non-sensitive variable edited here and by a peer: an unresolved conflict holding both values.
private func makeVariableConflict(_ store: SnippetStore, _ name: String, local: String, remote: String) throws {
    #expect(try store.applyRemote(try remoteVariable(name, "base-\(name)", revision: 1)) == .applied)
    try store.setVariable(name, to: local)
    guard case .conflict = try store.applyRemote(try remoteVariable(name, remote, revision: 2)) else { throw StoreError.invalid("no conflict") }
}

/// Read-only count, so inspecting a backup never writes to it.
private func scalarCount(_ url: URL, _ sql: String) -> Int64? {
    var db: OpaquePointer?
    defer { sqlite3_close_v2(db) }
    guard sqlite3_open_v2(url.path, &db, SQLITE_OPEN_READONLY, nil) == SQLITE_OK else { return nil }
    var st: OpaquePointer?
    defer { sqlite3_finalize(st) }
    guard sqlite3_prepare_v2(db, sql, -1, &st, nil) == SQLITE_OK, sqlite3_step(st) == SQLITE_ROW else { return nil }
    return sqlite3_column_int64(st, 0)
}

private func fileContains(_ url: URL, _ text: String) throws -> Bool { try Data(contentsOf: url).range(of: Data(text.utf8)) != nil }

/// Conflict copies store the payload as base64 inside JSON, so the remote secret is searched in that encoded form.
private func encodedPayload(_ name: String, _ value: String) throws -> String {
    try SnippetStore.payloadEncoder().encode(SnippetStore.VariablePayload(name: name, value: value, sensitive: false)).base64EncodedString()
}

private func remoteValue(_ conflict: SyncConflict?) throws -> String? {
    guard let payload = conflict?.remote.payload else { return nil }
    return try SnippetStore.payloadDecoder().decode(SnippetStore.VariablePayload.self, from: payload).value
}

private let localSecret = "local-sekrit-7f3a"
private let remoteSecret = "remote-sekrit-9b2c"

/// `token` conflicts and is then marked sensitive; `client` conflicts and stays non-sensitive.
private func storeWithConflicts() throws -> SnippetStore {
    let store = try SnippetStore(url: tempDB())
    try makeVariableConflict(store, "token", local: localSecret, remote: remoteSecret)
    try makeVariableConflict(store, "client", local: "local-acme", remote: "remote-acme")
    try store.setVariableFlags(name: "token", synced: true, sensitive: true)
    #expect(try Set(store.conflicts().map(\.recordID)) == ["token", "client"])
    return store
}

@Test func backupWithoutSensitiveDropsConflictCopiesOfVariablesMarkedSensitiveLater() throws {
    let store = try storeWithConflicts()
    let plain = try backupURL()
    try store.backup(to: plain)
    #expect(scalarCount(plain, "SELECT COUNT(*) FROM sync_conflicts WHERE kind = 'variable' AND record_id = 'token'") == 0)
    #expect(scalarCount(plain, "SELECT COUNT(*) FROM sync_state WHERE kind = 'variable' AND record_id = 'token'") == 0)
    #expect(scalarCount(plain, "SELECT COUNT(*) FROM variables WHERE name = 'token'") == 0)
    #expect(try !fileContains(plain, localSecret) && !fileContains(plain, remoteSecret))
    #expect(try !fileContains(plain, encodedPayload("token", remoteSecret)))
    #expect(scalarCount(plain, "SELECT COUNT(*) FROM sync_conflicts WHERE kind = 'variable' AND record_id = 'client' AND resolved = 0") == 1)
    #expect(try remoteValue(SnippetStore(url: plain).conflicts().first { $0.recordID == "client" }) == "remote-acme")
}

@Test func backupWithSensitiveKeepsTheConflictCopy() throws {
    let store = try storeWithConflicts()
    let full = try backupURL()
    try store.backup(to: full, includeSensitiveVariables: true)
    #expect(scalarCount(full, "SELECT COUNT(*) FROM sync_conflicts WHERE kind = 'variable' AND record_id = 'token' AND resolved = 0") == 1)
    #expect(try fileContains(full, localSecret)) // the variable itself, stored as plain text
    #expect(try fileContains(full, encodedPayload("token", remoteSecret))) // proves the encoded search above can match
    let conflicts = try SnippetStore(url: full).conflicts()
    #expect(Set(conflicts.map(\.recordID)) == ["token", "client"])
    #expect(try remoteValue(conflicts.first { $0.recordID == "token" }) == remoteSecret)
}

@Test func restoringAFilteredBackupKeepsNonSensitiveConflicts() throws {
    let store = try storeWithConflicts()
    let plain = try backupURL()
    try store.backup(to: plain)
    let live = tempDB()
    try SnippetStore(url: live).insert(Snippet(name: "other", shortcut: ";other", content: "other library"))
    _ = try SnippetStore.restore(from: plain, to: live)
    let restored = try SnippetStore(url: live)
    let conflicts = try restored.conflicts()
    #expect(conflicts.map(\.recordID) == ["client"])
    #expect(try restored.variableEntries().map(\.name) == ["client"])
    let remote = try #require(conflicts.first?.remote.payload)
    #expect(try SnippetStore.payloadDecoder().decode(SnippetStore.VariablePayload.self, from: remote).value == "remote-acme")
}

/// Synced variable `pin` at local revision 2: applied from a peer at revision 1, then marked sensitive here (+1).
private func sensitivePin() throws -> SnippetStore {
    let store = try SnippetStore(url: tempDB())
    #expect(try store.applyRemote(try remoteVariable("pin", "base", revision: 1)) == .applied)
    try store.setVariableFlags(name: "pin", synced: true, sensitive: true)
    return store
}

@Test func nonConflictingRemoteUpdateKeepsTheLocalSensitiveFlag() throws {
    let store = try sensitivePin()
    // Built on our revision 2 (base 2, no base hash): the "local changed since sync" branch applies it.
    #expect(try store.applyRemote(try remoteVariable("pin", "peer-value", revision: 3)) == .applied)
    let pin = try #require(try store.variableEntries().first { $0.name == "pin" })
    #expect(pin.value == "peer-value")
    #expect(pin.sensitive) // before the fix, the peer's payload (sensitive: false) cleared it
}

@Test func keepRemoteResolutionKeepsTheLocalSensitiveFlag() throws {
    let store = try sensitivePin()
    // Built on revision 1 while we are at 2: a concurrent edit, so it must be a conflict.
    guard case .conflict = try store.applyRemote(try remoteVariable("pin", "peer-value", revision: 2)) else {
        Issue.record("expected a conflict"); return
    }
    let conflict = try #require(try store.conflicts().first { $0.recordID == "pin" })
    try store.resolveConflict(conflict.id, resolution: .keepRemote)
    let pin = try #require(try store.variableEntries().first { $0.name == "pin" })
    #expect(pin.value == "peer-value")
    #expect(pin.sensitive)
    #expect(try store.conflicts().isEmpty)
}

/// The target folder may be cloud-synced: the unstripped copy and its journal must never be created there. A folder that
/// forbids deleting entries makes any temp file or journal made there either stay behind or fail the backup.
@Test func backupWithoutSensitiveNeverStagesTheFullCopyInTheTargetFolder() throws {
    let store = try SnippetStore(url: tempDB())
    try store.setVariable("token", to: localSecret, synced: false, sensitive: true)
    let target = try backupURL()
    let folder = target.deletingLastPathComponent()
    func chmodACL(_ args: [String]) throws {
        let p = try Process.run(URL(fileURLWithPath: "/bin/chmod"), arguments: args + [folder.path])
        p.waitUntilExit()
        #expect(p.terminationStatus == 0)
    }
    try chmodACL(["+a", "everyone deny delete_child"])
    defer { try? chmodACL(["-N"]) }
    try store.backup(to: target)
    #expect(try FileManager.default.contentsOfDirectory(atPath: folder.path) == [target.lastPathComponent])
    #expect(try !fileContains(target, localSecret))
    #expect(scalarCount(target, "SELECT count(*) FROM variables WHERE sensitive = 1") == 0)
}
