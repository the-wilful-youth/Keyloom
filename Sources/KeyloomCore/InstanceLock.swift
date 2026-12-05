import Foundation

/// Exclusive, non-blocking `flock` on a file, held for the life of the process. The kernel releases it when the
/// process exits or crashes, so there is no stale lock to clean up. Used to keep a second agent from running:
/// two agents would expand every shortcut twice.
public final class InstanceLock {
    private let fd: Int32

    private init(fd: Int32) { self.fd = fd }
    deinit { close(fd) } // closing the descriptor releases the lock

    /// Returns nil if another holder has the lock (or the file can't be opened).
    public static func acquire(at url: URL) -> InstanceLock? {
        try? FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true,
                                                 attributes: [.posixPermissions: 0o700])
        let fd = open(url.path, O_RDWR | O_CREAT | O_CLOEXEC | O_NOFOLLOW, 0o600)
        guard fd >= 0 else { return nil }
        guard flock(fd, LOCK_EX | LOCK_NB) == 0 else { close(fd); return nil }
        return InstanceLock(fd: fd)
    }
}
