import Foundation

/// Owner-only file creation for anything holding snippet data (database, backups, exports): files are created 0600
/// from the first byte with `O_NOFOLLOW`, never chmod-ed afterwards by path.
public enum OwnerOnlyFile {
    public struct Failure: Error, CustomStringConvertible {
        public let description: String
    }

    /// Writes `data` to `url` atomically: a 0600 temp file in the same directory (O_CREAT|O_EXCL|O_NOFOLLOW), fsync,
    /// then rename over `url` (a symlink at `url` is replaced, not followed).
    public static func write(_ data: Data, to url: URL) throws {
        let temp = try createTemp(near: url)
        do {
            let fd = open(temp.path, O_WRONLY | O_NOFOLLOW | O_CLOEXEC)
            guard fd >= 0 else { throw Failure(description: "cannot open \(temp.path): errno \(errno)") }
            defer { close(fd) }
            try data.withUnsafeBytes { buf in
                var offset = 0
                while offset < buf.count {
                    let n = Darwin.write(fd, buf.baseAddress! + offset, buf.count - offset)
                    if n < 0 { if errno == EINTR { continue }; throw Failure(description: "cannot write \(temp.path): errno \(errno)") }
                    offset += n
                }
            }
            guard fsync(fd) == 0 else { throw Failure(description: "cannot sync \(temp.path): errno \(errno)") }
            guard rename(temp.path, url.path) == 0 else { throw Failure(description: "cannot replace \(url.path): errno \(errno)") }
        } catch {
            unlink(temp.path)
            throw error
        }
    }

    /// A new empty 0600 file next to `target` (same volume, so link/rename onto `target` are atomic).
    public static func createTemp(near target: URL) throws -> URL {
        let temp = target.deletingLastPathComponent().appendingPathComponent(".\(target.lastPathComponent).\(UUID().uuidString).tmp")
        let fd = open(temp.path, O_CREAT | O_EXCL | O_WRONLY | O_NOFOLLOW | O_CLOEXEC, 0o600)
        guard fd >= 0 else { throw Failure(description: "cannot create \(temp.path): errno \(errno)") }
        close(fd)
        return temp
    }

    /// Opens or creates `url` 0600 without following a symlink and checks it is a regular file owned by this user.
    public static func createIfNeeded(_ url: URL) throws {
        let fd = open(url.path, O_CREAT | O_RDWR | O_NOFOLLOW | O_CLOEXEC, 0o600)
        guard fd >= 0 else { throw Failure(description: "cannot open \(url.path): errno \(errno)") }
        defer { close(fd) }
        var st = stat()
        guard fstat(fd, &st) == 0, (st.st_mode & S_IFMT) == S_IFREG, st.st_uid == getuid() else {
            throw Failure(description: "\(url.path) is not a regular file owned by you")
        }
        if st.st_mode & 0o077 != 0 { fchmod(fd, 0o600) }
    }

    /// Requires `dir` to be a directory owned by this user with no group/other access; tightens it to 0700 if we own it.
    public static func ensurePrivateDirectory(_ dir: URL) throws {
        var st = stat()
        guard lstat(dir.path, &st) == 0, (st.st_mode & S_IFMT) == S_IFDIR else { throw Failure(description: "\(dir.path) is not a directory") }
        guard st.st_uid == getuid() else { throw Failure(description: "\(dir.path) is not owned by you; refusing to keep data there") }
        if st.st_mode & 0o077 != 0, chmod(dir.path, 0o700) != 0 {
            throw Failure(description: "cannot make \(dir.path) private (0700): errno \(errno)")
        }
    }
}
