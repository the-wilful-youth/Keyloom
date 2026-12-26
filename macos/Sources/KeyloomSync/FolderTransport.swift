import Foundation

/// Moves opaque, already-encrypted files between devices. Implementations never see plaintext.
public protocol SyncTransport: AnyObject {
    func deviceIDs() throws -> [String]
    func readManifest(deviceID: String) throws -> Data?
    func writeManifest(_ data: Data, deviceID: String) throws
    /// Complete bundle files only (temp and provider conflict copies are skipped), any order.
    func bundleSequences(deviceID: String) throws -> [Int64]
    func readBundle(deviceID: String, sequence: Int64) throws -> Data?
    func writeBundle(_ data: Data, deviceID: String, sequence: Int64) throws
    /// Event-driven (no polling). `onChange` may fire in bursts; callers coalesce.
    func startWatching(onChange: @escaping () -> Void) throws
    func stopWatching()
}

/// A user-chosen folder (iCloud Drive, Syncthing, Dropbox, a USB disk…; Keyloom depends on none of them):
///
///     <url>/keyloom-sync/v1/devices/<deviceID>/manifest.klsm
///     <url>/keyloom-sync/v1/devices/<deviceID>/bundles/<sequence>.klsb
///     <url>/keyloom-sync/v1/sync-key        (the group's key, locked with the sync password)
///
/// Each device writes only its own folder, with temp file + rename. The live SQLite database is never placed here.
public final class FolderTransport: SyncTransport, SyncKeyFileStorage {
    public let url: URL
    public let maxFileBytes: Int
    public var rootURL: URL { url.appendingPathComponent("keyloom-sync/v1", isDirectory: true) }
    private var devicesURL: URL { rootURL.appendingPathComponent("devices", isDirectory: true) }

    private let fm = FileManager.default
    private let queue = DispatchQueue(label: "com.keyloom.sync.folder-watch")
    private let queueKey = DispatchSpecificKey<Bool>()
    private var sources: [String: DispatchSourceFileSystemObject] = [:]
    private var onChange: (() -> Void)?

    public init(url: URL, maxFileBytes: Int = SyncLimits().maxEnvelopeBytes) {
        self.url = url; self.maxFileBytes = maxFileBytes
        queue.setSpecific(key: queueKey, value: true)
    }

    deinit { stopWatching() }

    private func deviceURL(_ id: String) throws -> URL {
        guard isValidSyncDeviceID(id) else { throw SyncError.invalidDeviceID(id) }
        return devicesURL.appendingPathComponent(id, isDirectory: true)
    }

    private func bundleURL(_ id: String, _ seq: Int64) throws -> URL {
        try deviceURL(id).appendingPathComponent("bundles/\(seq).klsb")
    }

    public func deviceIDs() throws -> [String] {
        try list(devicesURL).filter { isValidSyncDeviceID($0) && isDirectory(devicesURL.appendingPathComponent($0)) }
    }

    public func readManifest(deviceID: String) throws -> Data? { try read(deviceURL(deviceID).appendingPathComponent("manifest.klsm")) }
    public func writeManifest(_ data: Data, deviceID: String) throws { try write(data, to: deviceURL(deviceID).appendingPathComponent("manifest.klsm")) }
    public func readBundle(deviceID: String, sequence: Int64) throws -> Data? { try read(bundleURL(deviceID, sequence)) }
    public func writeBundle(_ data: Data, deviceID: String, sequence: Int64) throws { try write(data, to: bundleURL(deviceID, sequence)) }

    public func readKeyFile() throws -> Data? { try read(rootURL.appendingPathComponent("sync-key")) }
    public func writeKeyFile(_ data: Data) throws { try write(data, to: rootURL.appendingPathComponent("sync-key")) }

    public func bundleSequences(deviceID: String) throws -> [Int64] {
        // Strict "<positive integer>.klsb": skips ".x.tmp", "5 2.klsb", "5 (conflicted copy).klsb", ".icloud" stubs.
        try list(deviceURL(deviceID).appendingPathComponent("bundles")).compactMap { name in
            guard name.hasSuffix(".klsb") else { return nil }
            let digits = name.dropLast(5)
            guard (1...18).contains(digits.count), digits.first != "0", digits.allSatisfy({ $0.isASCII && $0.isNumber }) else { return nil }
            return Int64(digits)
        }
    }

    // MARK: Files

    private func list(_ dir: URL) throws -> [String] {
        guard isDirectory(dir) else { return [] }
        do { return try fm.contentsOfDirectory(atPath: dir.path) } catch { throw SyncError.transport(error.localizedDescription) }
    }

    // Sync-folder files are hostile (threat model D-SY-9): never follow a symlink, read only bounded regular files.

    /// lstat: a symlink is never a directory.
    private func isDirectory(_ url: URL) -> Bool {
        var st = stat()
        return lstat(url.path, &st) == 0 && (st.st_mode & S_IFMT) == S_IFDIR
    }

    /// Every existing component between the chosen folder and `dir` must be a real directory (the chosen folder itself may be a link).
    private func requireRealDirectories(upTo dir: URL) throws {
        var path = url.path
        guard dir.path.hasPrefix(path) else { throw SyncError.transport("path outside the sync folder") }
        for component in dir.path.dropFirst(path.count).split(separator: "/") {
            path += "/" + component
            var st = stat()
            guard lstat(path, &st) == 0 else { return } // missing from here down: nothing to follow
            guard (st.st_mode & S_IFMT) == S_IFDIR else { throw SyncError.transport("\(path) is not a folder") }
        }
    }

    private func read(_ file: URL) throws -> Data? {
        try requireRealDirectories(upTo: file.deletingLastPathComponent())
        // O_NONBLOCK: opening a planted FIFO must not wait for a writer.
        let fd = open(file.path, O_RDONLY | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC)
        guard fd >= 0 else {
            if errno == ENOENT { return nil }
            throw SyncError.transport(errno == ELOOP ? "\(file.lastPathComponent) is a symbolic link" : String(cString: strerror(errno)))
        }
        let handle = FileHandle(fileDescriptor: fd, closeOnDealloc: true)
        var st = stat()
        guard fstat(fd, &st) == 0 else { throw SyncError.transport(String(cString: strerror(errno))) }
        guard (st.st_mode & S_IFMT) == S_IFREG else { throw SyncError.transport("\(file.lastPathComponent) is not a regular file") }
        guard st.st_size <= maxFileBytes else { throw SyncError.oversize }
        do {
            let data = try handle.read(upToCount: maxFileBytes + 1) ?? Data()
            guard data.count <= maxFileBytes else { throw SyncError.oversize } // grew after fstat
            return data
        } catch let error as SyncError { throw error } catch {
            throw SyncError.transport(error.localizedDescription)
        }
    }

    /// Hidden temp file in the destination directory, then rename(2), so readers see the old or the new file, never half.
    private func write(_ data: Data, to file: URL) throws {
        let dir = file.deletingLastPathComponent()
        let temp = dir.appendingPathComponent(".\(file.lastPathComponent).\(UUID().uuidString).tmp")
        do {
            try requireRealDirectories(upTo: dir) // else createDirectory and the write would land wherever a link points
            try fm.createDirectory(at: dir, withIntermediateDirectories: true)
            try data.write(to: temp)
            guard rename(temp.path, file.path) == 0 else { throw SyncError.transport(String(cString: strerror(errno))) }
        } catch {
            try? fm.removeItem(at: temp)
            throw (error as? SyncError) ?? SyncError.transport(error.localizedDescription)
        }
    }

    // MARK: Watching

    /// Vnode sources (O_EVTONLY) on the chosen folder, the sync tree, every device folder and its bundles folder.
    /// Any event re-scans which directories exist (re-arming after rename/delete) and calls `onChange` on a private queue.
    public func startWatching(onChange: @escaping () -> Void) throws {
        do {
            try requireRealDirectories(upTo: devicesURL)
            try fm.createDirectory(at: devicesURL, withIntermediateDirectories: true)
        } catch {
            throw (error as? SyncError) ?? SyncError.transport(error.localizedDescription)
        }
        onQueue { self.onChange = onChange; self.rearm() }
    }

    public func stopWatching() {
        onQueue {
            self.onChange = nil
            self.sources.values.forEach { $0.cancel() }
            self.sources.removeAll()
        }
    }

    private func onQueue(_ work: () -> Void) {
        if DispatchQueue.getSpecific(key: queueKey) == true { work() } else { queue.sync(execute: work) }
    }

    private func rearm() {
        guard onChange != nil else { return }
        var wanted = [url, url.appendingPathComponent("keyloom-sync"), rootURL, devicesURL]
        for id in (try? deviceIDs()) ?? [] {
            let dir = devicesURL.appendingPathComponent(id)
            wanted += [dir, dir.appendingPathComponent("bundles")]
        }
        let paths = Set(wanted.map(\.path))
        for (path, source) in sources where !paths.contains(path) { source.cancel(); sources[path] = nil }
        for path in paths where sources[path] == nil {
            let fd = open(path, O_EVTONLY)
            guard fd >= 0 else { continue } // doesn't exist yet: its parent's watcher will notice it appearing
            let source = DispatchSource.makeFileSystemObjectSource(fileDescriptor: fd, eventMask: [.write, .delete, .rename, .extend],
                                                                   queue: queue)
            source.setEventHandler { [weak self, weak source] in
                guard let self, let source else { return }
                if !source.data.isDisjoint(with: [.delete, .rename]) { source.cancel(); self.sources[path] = nil }
                self.rearm()
                self.onChange?()
            }
            source.setCancelHandler { close(fd) }
            sources[path] = source
            source.resume()
        }
    }
}
