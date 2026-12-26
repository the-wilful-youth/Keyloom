import Foundation

/// Cross-process coordination for database maintenance (restore, repair, Delete All). One advisory `flock` file per
/// data folder:
/// - maintenance takes it exclusively;
/// - cooperating writers (the CLI, the app's library, template, exclusion and sync writes) take it shared.
///
/// Neither side waits: whoever finds the lock taken refuses with a message, so nothing blocks or polls. The kernel
/// releases a lock when its process exits, so a crash can't leave a stale lock.
///
/// Every read-write `SnippetStore` holds the shared lock for the connection's whole lifetime, so no cooperating
/// connection opened before a replacement can survive it and write to the obsolete file. That covers the app, the CLI and
/// the agent. SnippetLibrary keeps an idle connection instead and revalidates it under a per-access shared lock.
/// Maintenance also stops the agent and holds its single-instance lock (`agentLockURL`). Non-cooperating tools, such as
/// a `sqlite3` shell, are not covered.
///
/// The lock file must never be unlinked while it is held; otherwise another process could lock a new file at the same
/// path. Restore and repair replace only the database file. Delete All renames the whole folder away first
/// (LocalData.erase), so the path is free for new data only after the old data is unreachable.
public final class DatabaseMaintenanceLock: @unchecked Sendable {
    public enum Mode: Sendable { case shared, exclusive }

    public static let fileName = "data-maintenance.lock"
    /// The expansion agent's single-instance lock (KeyloomAgent `main.swift`), always next to the real data.
    public static func agentLockURL(home: URL = FileManager.default.homeDirectoryForCurrentUser) -> URL {
        home.appendingPathComponent("Library/Application Support/Keyloom/agent.lock")
    }

    private static let registry = NSLock()
    /// Folders this process holds exclusively: its own writes during its maintenance are coordinated in-process
    /// (DataOperationLock), so a shared request from this process is granted without a second `flock`.
    nonisolated(unsafe) private static var exclusiveFolders: [String: Int] = [:]

    private let fd: Int32
    private let folder: String?

    private init(fd: Int32, folder: String?) { self.fd = fd; self.folder = folder }

    deinit {
        // Unlock before closing: a process spawned meanwhile shares the open file until its exec, so close alone can keep the lock.
        if fd >= 0 { flock(fd, LOCK_UN); close(fd) }
        if let folder {
            Self.registry.withLock {
                Self.exclusiveFolders[folder, default: 1] -= 1
                if Self.exclusiveFolders[folder] == 0 { Self.exclusiveFolders[folder] = nil }
            }
        }
    }

    public static func lockURL(forDatabase storeURL: URL) -> URL {
        lockURL(forFolder: storeURL.deletingLastPathComponent())
    }

    public static func lockURL(forFolder folder: URL) -> URL {
        folder.standardizedFileURL.appendingPathComponent(fileName)
    }

    /// Takes the lock for the database at `storeURL` without waiting; nil if another process holds it in a conflicting mode.
    /// Throws when the lock file can't be opened: callers treat that as "not coordinated" and refuse (fail closed).
    public static func tryAcquire(forDatabase storeURL: URL, _ mode: Mode) throws -> DatabaseMaintenanceLock? {
        try tryAcquire(at: lockURL(forDatabase: storeURL), mode)
    }

    public static func tryAcquire(forFolder folder: URL, _ mode: Mode) throws -> DatabaseMaintenanceLock? {
        try tryAcquire(at: lockURL(forFolder: folder), mode)
    }

    /// `bypassingProcessRegistry`: tests only, to act as another process (its own descriptor, no in-process grant).
    static func tryAcquire(at url: URL, _ mode: Mode, bypassingProcessRegistry: Bool = false) throws -> DatabaseMaintenanceLock? {
        try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true,
                                                attributes: [.posixPermissions: 0o700])
        // The real path, so /var vs /private/var (or any symlinked spelling) names the same folder in the registry.
        guard let real = realpath(url.deletingLastPathComponent().path, nil) else {
            throw StoreError.invalid("cannot resolve \(url.deletingLastPathComponent().path): errno \(errno)")
        }
        let folder = String(cString: real)
        free(real)
        if mode == .shared, !bypassingProcessRegistry, registry.withLock({ exclusiveFolders[folder] != nil }) {
            return DatabaseMaintenanceLock(fd: -1, folder: nil)
        }
        let (fd, failure) = openLocked(url.path, mode == .exclusive ? LOCK_EX : LOCK_SH)
        guard fd >= 0 else {
            if failure == EWOULDBLOCK { return nil }
            throw StoreError.invalid("cannot open or lock \(url.path): errno \(failure)")
        }
        guard mode == .exclusive, !bypassingProcessRegistry else { return DatabaseMaintenanceLock(fd: fd, folder: nil) }
        registry.withLock { exclusiveFolders[folder, default: 0] += 1 }
        return DatabaseMaintenanceLock(fd: fd, folder: folder)
    }

    /// Non-blocking `flock` on the agent's single-instance lock. Holding it proves that no agent process is alive:
    /// every agent takes it before anything else and keeps it for life. It also makes any agent that launchd, a login
    /// item or a concurrent start launches exit at once (exit 0, which KeepAlive doesn't restart). PID-independent, so
    /// PID reuse can't fool it. nil: an agent still holds it.
    public static func tryHoldAgentLock(at url: URL = agentLockURL()) -> DatabaseMaintenanceLock? {
        try? FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true,
                                                 attributes: [.posixPermissions: 0o700])
        let fd = openLocked(url.path, LOCK_EX).fd
        return fd >= 0 ? DatabaseMaintenanceLock(fd: fd, folder: nil) : nil
    }

    /// Non-blocking open + `flock`, then checks that the locked file is still the one at `path`: if Delete All renamed or
    /// removed it between the two calls, the lock would be on an unreachable inode that no other process can see.
    /// Retries once on a mismatch, then reports EWOULDBLOCK (busy). Returns the descriptor, or -1 and the errno.
    static func openLocked(_ path: String, _ operation: Int32) -> (fd: Int32, errno: Int32) {
        for _ in 0..<2 {
            let fd = open(path, O_RDWR | O_CREAT | O_CLOEXEC | O_NOFOLLOW, 0o600)
            guard fd >= 0 else { return (-1, errno) }
            guard flock(fd, operation | LOCK_NB) == 0 else { let failure = errno; close(fd); return (-1, failure) }
            if isCurrent(fd, path) { return (fd, 0) }
            close(fd)
        }
        return (-1, EWOULDBLOCK)
    }

    /// True if `fd` is the file now at `path` (same device and inode; the lock file itself is never a symlink).
    static func isCurrent(_ fd: Int32, _ path: String) -> Bool {
        var held = stat(), named = stat()
        return fstat(fd, &held) == 0 && lstat(path, &named) == 0 && held.st_dev == named.st_dev && held.st_ino == named.st_ino
    }

    public static let busyMessage = "Another Keyloom process is replacing or repairing the database. Try again when it has finished."
}
