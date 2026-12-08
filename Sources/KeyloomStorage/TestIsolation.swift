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
    public static func resolve(home: URL = FileManager.default.homeDirectoryForCurrentUser,
                               environment: [String: String] = ProcessInfo.processInfo.environment) -> Result<URL?, Refusal> {
        let marker = markerURL(home: home)
        guard FileManager.default.fileExists(atPath: marker.path) else { return .success(nil) }
        guard let text = try? String(contentsOf: marker, encoding: .utf8),
              let path = text.split(whereSeparator: \.isNewline).first.map(String.init)?
                  .trimmingCharacters(in: .whitespaces), !path.isEmpty else {
            return .failure(Refusal("the test-isolation marker is unreadable or empty"))
        }
        guard path.hasPrefix("/") else { return .failure(Refusal("the test database path isn't absolute: \(path)")) }
        let url = URL(fileURLWithPath: path).standardizedFileURL
        let support = supportDirectory(home: home).standardizedFileURL.path
        guard !url.path.hasPrefix(support + "/") else {
            return .failure(Refusal("the test database must not live in the real data folder: \(url.path)"))
        }
        var isDirectory: ObjCBool = false
        guard FileManager.default.fileExists(atPath: url.path, isDirectory: &isDirectory), !isDirectory.boolValue else {
            return .failure(Refusal("the test database doesn't exist: \(url.path)"))
        }
        if let env = environment["KEYLOOM_DB"], !env.isEmpty,
           URL(fileURLWithPath: env).standardizedFileURL.path != url.path {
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
