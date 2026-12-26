import Foundation

/// Fail-closed test-database isolation for runtime validation sessions.
///
/// A marker file, `~/Library/Application Support/Keyloom/test-isolation`, names a disposable database. While it exists,
/// every Keyloom process (launchd agent, app, CLI, diagnose children) uses that database, even after a restart and
/// without any environment variable. If the marker is invalid, processes refuse to start (EX_CONFIG) instead of
/// falling back to the real database. No marker: normal behaviour, unchanged.
public enum TestIsolation {
    public static let exitCode: Int32 = 78 // EX_CONFIG: launchd's KeepAlive (crashes only) doesn't restart it

    public static func supportDirectory(home: URL) -> URL {
        home.appendingPathComponent("Library/Application Support/Keyloom", isDirectory: true)
    }

    public static func markerURL(home: URL) -> URL { supportDirectory(home: home).appendingPathComponent("test-isolation") }

    /// `.success(nil)`: no isolation configured. `.success(url)`: use this test database. `.failure`: refuse to start.
    /// Latched: once a process has resolved a test database, a later missing or different marker refuses instead of
    /// switching (e.g. to the real database after teardown removed the marker under a still-running process).
    public static func resolve(home: URL = FileManager.default.homeDirectoryForCurrentUser,
                               environment: [String: String] = ProcessInfo.processInfo.environment) -> Result<URL?, Refusal> {
        resolve(home: home, environment: environment, latch: .process)
    }

    static func resolve(home: URL, environment: [String: String], latch: Latch) -> Result<URL?, Refusal> {
        latch.check(evaluate(home: home, environment: environment))
    }

    /// True when this process is, or must be treated as, in an isolated session: bound to a test database, a marker
    /// resolves now, or isolation is refused (fail closed). Callers then skip production side effects (Keychain, login
    /// items, the agent's launchd job). Once bound, answered from the latch; before that, one marker stat per call.
    public static var isActive: Bool {
        isActive(home: FileManager.default.homeDirectoryForCurrentUser, environment: ProcessInfo.processInfo.environment,
                 latch: .process)
    }

    static func isActive(home: URL, environment: [String: String], latch: Latch) -> Bool {
        if latch.isBound { return true }
        if case .success(nil) = resolve(home: home, environment: environment, latch: latch) { return false }
        return true
    }

    /// Process-wide memory of the first test database resolved. Tests inject a fresh instance.
    final class Latch: @unchecked Sendable { // state guarded by `lock`
        static let process = Latch()
        private let lock = NSLock()
        private var bound: URL?
        var isBound: Bool { lock.withLock { bound != nil } }

        func check(_ result: Result<URL?, Refusal>) -> Result<URL?, Refusal> {
            lock.lock(); defer { lock.unlock() }
            guard let bound else {
                if case .success(let url?) = result { self.bound = url }
                return result
            }
            if case .success(let url?) = result, url == bound { return result }
            if case .failure = result { return result }
            return .failure(Refusal("this process was bound to the test database \(bound.path); the test-isolation marker "
                                    + "is now missing or points elsewhere (restart the process)"))
        }
    }

    private static func evaluate(home: URL, environment: [String: String]) -> Result<URL?, Refusal> {
        let marker = markerURL(home: home)
        // lstat, not fileExists: a dangling symlink must not read as "no marker" (fail open), and a symlink to a FIFO or
        // device must not be read unbounded. Only a missing marker means normal behaviour; anything else unusual refuses.
        var info = stat()
        if lstat(marker.path, &info) != 0 {
            if errno == ENOENT { return .success(nil) }
            return .failure(Refusal("the test-isolation marker can't be checked (\(String(cString: strerror(errno))))"))
        }
        guard (info.st_mode & S_IFMT) == S_IFREG else {
            return .failure(Refusal("the test-isolation marker must be a regular file, not a link or special file"))
        }
        guard let text = try? String(contentsOf: marker, encoding: .utf8),
              let path = text.split(whereSeparator: \.isNewline).first.map(String.init)?
                  .trimmingCharacters(in: .whitespaces), !path.isEmpty else {
            return .failure(Refusal("the test-isolation marker is unreadable or empty"))
        }
        guard path.hasPrefix("/") else { return .failure(Refusal("the test database path isn't absolute: \(path)")) }
        let requested = URL(fileURLWithPath: path).standardizedFileURL
        let parentURL = requested.deletingLastPathComponent().resolvingSymlinksInPath().standardizedFileURL
        let url = parentURL.appendingPathComponent(requested.lastPathComponent, isDirectory: false)
        let support = supportDirectory(home: home).resolvingSymlinksInPath().standardizedFileURL.path.lowercased()
        let resolved = url.resolvingSymlinksInPath().standardizedFileURL.path.lowercased()
        let parent = parentURL.path.lowercased()
        guard resolved != support, !resolved.hasPrefix(support + "/"), parent != support,
              !parent.hasPrefix(support + "/") else {
            return .failure(Refusal("the test database must not live in the real data folder: \(url.path)"))
        }
        var file = stat()
        guard lstat(url.path, &file) == 0, (file.st_mode & S_IFMT) == S_IFREG else {
            return .failure(Refusal("the test database must be an existing regular file: \(url.path)"))
        }
        guard file.st_nlink == 1 else {
            return .failure(Refusal("the test database must be a separate copy, not a hard link: \(url.path)"))
        }
        if let env = environment["KEYLOOM_DB"], !env.isEmpty,
           URL(fileURLWithPath: env).resolvingSymlinksInPath().standardizedFileURL.path != url.path {
            return .failure(Refusal("KEYLOOM_DB (\(env)) differs from the test database (\(url.path))"))
        }
        return .success(url)
    }

    /// Call first thing in every entry point: exits with `exitCode` if isolation is configured but invalid.
    public static func enforce(_ process: String) {
        if case .failure(let refusal) = resolve() {
            FileHandle.standardError.write(Data("\(process): refusing to start: \(refusal.message) (test isolation)\n".utf8))
            exit(exitCode)
        }
    }

    public struct Refusal: Error, Equatable, Sendable {
        public let message: String
        public init(_ message: String) { self.message = message }
    }
}
