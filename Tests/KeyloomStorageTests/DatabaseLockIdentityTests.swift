import Foundation
import Testing
@testable import KeyloomStorage

private func tempFolder() throws -> URL {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent("keyloom-lock-\(UUID().uuidString)/Keyloom")
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    return dir
}

/// Delete All renames the data folder away between another process's open() and flock(): the lock it then gets is on
/// an unreachable inode. The identity check must notice, and a new lock must land on the file now at the path.
@Test func lockOnAFileRenamedAwayIsNotTreatedAsHeld() throws {
    let dir = try tempFolder()
    defer { try? FileManager.default.removeItem(at: dir.deletingLastPathComponent()) }
    let path = DatabaseMaintenanceLock.lockURL(forFolder: dir).path
    let stale = open(path, O_RDWR | O_CREAT | O_CLOEXEC, 0o600)
    #expect(stale >= 0)
    defer { close(stale) }
    #expect(DatabaseMaintenanceLock.isCurrent(stale, path))
    try FileManager.default.moveItem(at: dir, to: dir.deletingLastPathComponent().appendingPathComponent(".Keyloom-deleting"))
    #expect(flock(stale, LOCK_SH | LOCK_NB) == 0)           // flock on the unlinked inode still succeeds (BSD semantics)
    #expect(!DatabaseMaintenanceLock.isCurrent(stale, path))  // but it is no longer the file at the path

    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    let fresh = DatabaseMaintenanceLock.openLocked(path, LOCK_EX)
    #expect(fresh.fd >= 0 && DatabaseMaintenanceLock.isCurrent(fresh.fd, path))
    defer { if fresh.fd >= 0 { close(fresh.fd) } }
    // The stale shared lock does not block the new file, which is why the check matters; a holder of the new file does.
    #expect(try DatabaseMaintenanceLock.tryAcquire(at: URL(fileURLWithPath: path), .shared, bypassingProcessRegistry: true) == nil)
    #expect(DatabaseMaintenanceLock.tryHoldAgentLock(at: dir.appendingPathComponent("agent.lock")) != nil)
}

/// The agent re-reads after a transient failure (a restore/repair holding the lock), not after a corrupt file.
@Test func onlyLockAndBusyFailuresAreTransient() {
    #expect(StoreError.conflict(DatabaseMaintenanceLock.busyMessage).isTransient)
    #expect(StoreError.sqlite(code: 5, message: "database is locked").isTransient)       // SQLITE_BUSY
    #expect(StoreError.sqlite(code: 6 | (1 << 8), message: "locked").isTransient)         // SQLITE_LOCKED_SHAREDCACHE
    #expect(!StoreError.corrupt("bad page").isTransient)
    #expect(!StoreError.conflict("duplicate shortcut").isTransient)
    #expect(!StoreError.sqlite(code: 11, message: "malformed").isTransient)               // SQLITE_CORRUPT
    #expect(!StoreError.newerSchema(found: 9, supported: 4).isTransient)
}


/// A process spawned while a lock is held shares its descriptor until the child's exec (O_CLOEXEC acts only then), so
/// releasing must unlock, not just close. Modelled deterministically with a dup of the same open file description.
@Test func releasingTheLockUnlocksEvenWhileTheDescriptorIsShared() throws {
    let url = FileManager.default.temporaryDirectory.appendingPathComponent("keyloom-lock-\(UUID().uuidString)/\(DatabaseMaintenanceLock.fileName)")
    defer { try? FileManager.default.removeItem(at: url.deletingLastPathComponent()) }
    var held = try DatabaseMaintenanceLock.tryAcquire(at: url, .exclusive, bypassingProcessRegistry: true)
    var path = [CChar](repeating: 0, count: Int(MAXPATHLEN))
    let original = (Int32(0)..<4096).first { fcntl($0, F_GETPATH, &path) == 0 && String(decoding: path.prefix { $0 != 0 }.map { UInt8(bitPattern: $0) }, as: UTF8.self).hasSuffix(url.deletingLastPathComponent().lastPathComponent + "/" + DatabaseMaintenanceLock.fileName) }
    let shared = dup(try #require(original)) // what a concurrently spawned child holds until its exec
    defer { close(shared) }
    #expect(held != nil)
    held = nil
    #expect(try DatabaseMaintenanceLock.tryAcquire(at: url, .shared, bypassingProcessRegistry: true) != nil)
}
