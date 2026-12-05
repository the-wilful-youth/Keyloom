import Foundation
import KeyloomUpdate

/// Manual, verified updates (docs/DISTRIBUTION.md "Updates"). Network access happens only inside `check()` and
/// `download()`, both started by an explicit click. Nothing is installed: the verified ZIP is handed to the user.
@MainActor @Observable
public final class UpdateChecker {
    public enum State: Equatable {
        case idle, checking
        /// The bundled public key is the placeholder (or invalid): updates can't be verified in this build.
        case unverifiable
        case upToDate(String)
        case available(version: String, notes: String)
        /// Newer, but needs a newer macOS.
        case unsupported(version: String, minimumSystem: String)
        case downloading
        /// Verified artifact, ready to reveal in Finder.
        case downloaded(URL)
        case failed(String)
    }

    /// Fetches the bytes at a URL. Injected so tests never touch the network.
    public typealias Fetcher = @Sendable (URL) async throws -> Data
    /// Downloads to a temporary file and returns its location.
    public typealias Downloader = @Sendable (URL) async throws -> URL

    public static let releasesPage = URL(string: "https://github.com/the-wilful-youth/Keyloom/releases/latest")!
    public static let manifestURL = URL(string: "https://github.com/the-wilful-youth/Keyloom/releases/latest/download/manifest.json")!

    public private(set) var state: State = .idle
    @ObservationIgnored private let publicKeyFile: String?
    @ObservationIgnored private let currentVersion: String
    @ObservationIgnored private let systemVersion: OperatingSystemVersion
    @ObservationIgnored private let fetch: Fetcher
    @ObservationIgnored private let downloader: Downloader
    @ObservationIgnored private var manifest: UpdateManifest?
    @ObservationIgnored private let defaults: UserDefaults
    @ObservationIgnored private let now: @Sendable () -> Date

    /// UserDefaults keys. `lastAcceptedKey` holds JSON `[channel: UpdateRecord]` (replay/freeze floor, docs/UPDATES.md).
    public static let lastAcceptedKey = "updateLastAcceptedManifest"
    /// Bool, default false: also offer prereleases (`1.2.0-beta.1`). No UI yet; `defaults write com.keyloom.app …`.
    public static let includePrereleasesKey = "updateIncludePrereleases"

    public init(publicKeyFile: String? = UpdateChecker.bundledPublicKey(),
                currentVersion: String = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "0",
                systemVersion: OperatingSystemVersion = ProcessInfo.processInfo.operatingSystemVersion,
                defaults: UserDefaults = .standard, now: @escaping @Sendable () -> Date = { Date() },
                fetch: @escaping Fetcher = UpdateChecker.urlSessionFetch, download: @escaping Downloader = UpdateChecker.urlSessionDownload) {
        self.publicKeyFile = publicKeyFile
        self.currentVersion = currentVersion
        self.systemVersion = systemVersion
        self.defaults = defaults
        self.now = now
        self.fetch = fetch
        self.downloader = download
    }

    /// The key is read only from inside the (signed) app bundle, never from Application Support or the environment
    /// (SECURITY_REVIEW D-UP-5). Scripts/bundle-app.sh copies Packaging/update-public-key.txt to Contents/Resources.
    public nonisolated static func bundledPublicKey(in bundle: Bundle = .main) -> String? {
        bundle.url(forResource: "update-public-key", withExtension: "txt").flatMap { try? String(contentsOf: $0, encoding: .utf8) }
    }

    var lastAccepted: [UpdatePolicy.Channel: UpdateRecord] {
        get { defaults.data(forKey: Self.lastAcceptedKey).flatMap { try? JSONDecoder().decode([UpdatePolicy.Channel: UpdateRecord].self, from: $0) } ?? [:] }
        set { defaults.set(try? JSONEncoder().encode(newValue), forKey: Self.lastAcceptedKey) }
    }

    private var verifier: UpdateVerifier? { publicKeyFile.flatMap { try? UpdateVerifier(publicKeyFile: $0) } }

    public func check() async {
        guard state != .checking, state != .downloading else { return }
        guard let verifier else { state = .unverifiable; return } // no network at all without a key
        state = .checking
        do {
            let data = try await fetch(Self.manifestURL)
            let signature = try await fetch(Self.manifestURL.appendingPathExtension("sig"))
            guard data.count <= 1 << 20, signature.count <= 4096 else { throw UpdateError.malformedManifest("too large") }
            let m = try verifier.verifyManifest(data, signature: String(decoding: signature, as: UTF8.self))
            var stored = lastAccepted
            let policy = UpdatePolicy(currentVersion: currentVersion, includePrereleases: defaults.bool(forKey: Self.includePrereleasesKey),
                                      lastAccepted: stored, now: now())
            let (decision, record) = try policy.evaluate(m)
            if let record { stored[try UpdatePolicy.channel(of: m)] = record; lastAccepted = stored }
            guard decision == .offer else { state = .upToDate(currentVersion); return }
            let min = try SemanticVersion(m.minimumSystemVersion)
            guard ProcessInfo.compare(systemVersion, min) else {
                state = .unsupported(version: m.version, minimumSystem: m.minimumSystemVersion); return
            }
            manifest = m
            state = .available(version: m.version, notes: m.releaseNotes)
        } catch {
            state = .failed(Self.describe(error))
        }
    }

    /// Downloads the artifact of the verified manifest and checks its size and SHA-256; a mismatch deletes it.
    public func download() async {
        guard case .available = state, let manifest, let verifier else { return }
        state = .downloading
        do {
            let temp = try await downloader(manifest.url)
            let dir = FileManager.default.temporaryDirectory.appendingPathComponent("Keyloom-update-\(UUID().uuidString)")
            try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
            // Name from the validated version, never from the URL's last path component ("..", odd characters).
            let ext = manifest.url.pathExtension.lowercased() == "dmg" ? "dmg" : "zip"
            let file = dir.appendingPathComponent("Keyloom-\(try SemanticVersion(manifest.version)).\(ext)")
            try FileManager.default.moveItem(at: temp, to: file)
            // Verify the exact file the user is shown, then make it read-only so it isn't edited in place afterwards.
            do {
                try verifier.verifyArtifact(at: file, against: manifest)
                try FileManager.default.setAttributes([.posixPermissions: 0o400], ofItemAtPath: file.path)
            } catch {
                try? FileManager.default.removeItem(at: dir)
                throw error
            }
            state = .downloaded(file)
        } catch {
            state = .failed(Self.describe(error))
        }
    }

    public func reset() { state = .idle; manifest = nil }

    static func describe(_ error: Error) -> String {
        switch error as? UpdateError {
        case .badSignature?, .invalidSignatureEncoding?: return "The update information isn't signed by Keyloom's key. Nothing was downloaded."
        case .hashMismatch?, .sizeMismatch?: return "The download doesn't match the signed checksum and was deleted."
        case .insecureURL?: return "The update points to an insecure address. Nothing was downloaded."
        case .expired?: return "The update information has expired (possibly an old copy replayed). Nothing was downloaded."
        case .staleManifest?: return "The update information is older than what this Mac has already seen (possibly an old copy replayed). Nothing was downloaded."
        case let e?: return "The update information is invalid (\(e))."
        case nil: return error.localizedDescription
        }
    }

    public nonisolated static let urlSessionFetch: Fetcher = { url in
        let (data, response) = try await URLSession.shared.data(from: url)
        guard (response as? HTTPURLResponse)?.statusCode == 200 else { throw URLError(.badServerResponse) }
        return data
    }

    public nonisolated static let urlSessionDownload: Downloader = { url in
        let (file, response) = try await URLSession.shared.download(from: url)
        guard (response as? HTTPURLResponse)?.statusCode == 200 else { throw URLError(.badServerResponse) }
        return file
    }
}

private extension ProcessInfo {
    /// `running` ≥ `minimum`.
    static func compare(_ running: OperatingSystemVersion, _ minimum: SemanticVersion) -> Bool {
        (running.majorVersion, running.minorVersion, running.patchVersion) >= (minimum.major, minimum.minor, minimum.patch)
    }
}
