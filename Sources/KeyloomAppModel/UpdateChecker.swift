import Foundation
import KeyloomUpdate

/// Verified updates (docs/development/updates.md). Network access happens only inside `check()` and `download()`:
/// on a click, or once a day from `checkIfDue()` unless turned off. Installing is UpdateInstaller's job, only on a click.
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
    /// Test seam: returns a local file holding the artifact. nil (default) streams it from the network.
    public typealias Downloader = @Sendable (URL) async throws -> URL

    public static let releasesPage = URL(string: "https://github.com/the-wilful-youth/Keyloom/releases")!
    /// Releases are discovered through the GitHub REST API (unauthenticated, only from `check()`) because
    /// `releases/latest` never resolves to a GitHub pre-release, so beta builds couldn't see betas (docs/development/updates.md).
    public static let releasesAPI = URL(string: "https://api.github.com/repos/the-wilful-youth/Keyloom/releases")!
    nonisolated static let perPage = 30, maxPages = 5 // plain constants, read by nonisolated test fakes
    /// Exact asset names on every release (docs/development/updates.md "Signing a release manifest").
    static let manifestAsset = "manifest.json", signatureAsset = "manifest.json.sig"
    /// Hosts allowed for the (unsigned) asset URLs the API returns. The manifest is then signature-checked anyway.
    static let assetHosts: Set<String> = ["github.com", "objects.githubusercontent.com"]

    /// Release discovery failures (the signed-manifest failures stay `UpdateError`).
    enum ReleaseError: Error, Equatable {
        case http(Int)                   // non-200 answer; 403/429 is GitHub's rate limit
        case malformedReleaseList
        case incomplete(String)          // newest eligible release lacks manifest.json or manifest.json.sig
        case untrustedAssetURL
        case versionMismatch(tag: String, manifest: String)
    }

    /// The fields of a GitHub release this checker reads (snake_case keys converted).
    struct Release: Decodable {
        struct Asset: Decodable { let name: String; let browserDownloadUrl: URL }
        let tagName: String, draft: Bool, prerelease: Bool, assets: [Asset]
    }

    public private(set) var state: State = .idle
    @ObservationIgnored private let publicKeyFile: String?
    @ObservationIgnored private let currentVersion: String
    @ObservationIgnored private let systemVersion: OperatingSystemVersion
    @ObservationIgnored private let fetch: Fetcher
    @ObservationIgnored private let downloader: Downloader?
    @ObservationIgnored private var manifest: UpdateManifest?
    @ObservationIgnored private let defaults: UserDefaults
    @ObservationIgnored private let now: @Sendable () -> Date

    /// UserDefaults keys. `lastAcceptedKey` holds JSON `[channel: UpdateRecord]` (replay/freeze floor, docs/development/updates.md).
    public static let lastAcceptedKey = "updateLastAcceptedManifest"
    /// Bool, default false (true on a prerelease build): also offer prereleases (`1.2.0-beta.1`). No UI yet; `defaults write com.keyloom.app …`.
    public static let includePrereleasesKey = "updateIncludePrereleases"
    /// Bool, default true: check once a day in the background (Settings → About).
    public static let automaticChecksKey = "updateAutomaticChecks"
    /// Date of the last check that reached the network, manual or automatic.
    static let lastCheckKey = "updateLastCheck"
    static let checkInterval: TimeInterval = 24 * 3600

    public init(publicKeyFile: String? = UpdateChecker.bundledPublicKey(),
                currentVersion: String = UpdateChecker.bundleVersion(),
                systemVersion: OperatingSystemVersion = ProcessInfo.processInfo.operatingSystemVersion,
                defaults: UserDefaults = .standard, now: @escaping @Sendable () -> Date = { Date() },
                fetch: @escaping Fetcher = UpdateChecker.urlSessionFetch, download: Downloader? = nil) {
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

    /// `KeyloomVersion` (full SemVer, e.g. `1.0.0-beta.1`) when present, since CFBundleShortVersionString must stay
    /// numeric; otherwise CFBundleShortVersionString. A beta must know it is one, or the final release isn't offered.
    public nonisolated static func bundleVersion(in bundle: Bundle = .main) -> String {
        bundle.object(forInfoDictionaryKey: "KeyloomVersion") as? String
            ?? bundle.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "0"
    }

    var lastAccepted: [UpdatePolicy.Channel: UpdateRecord] {
        get { defaults.data(forKey: Self.lastAcceptedKey).flatMap { try? JSONDecoder().decode([UpdatePolicy.Channel: UpdateRecord].self, from: $0) } ?? [:] }
        set { defaults.set(try? JSONEncoder().encode(newValue), forKey: Self.lastAcceptedKey) }
    }

    /// The user's setting if set; otherwise on when the running build is itself a prerelease (beta.1 → beta.2).
    var includePrereleases: Bool {
        defaults.object(forKey: Self.includePrereleasesKey) as? Bool ?? ((try? SemanticVersion(currentVersion))?.isPrerelease ?? false)
    }

    private var verifier: UpdateVerifier? { publicKeyFile.flatMap { try? UpdateVerifier(publicKeyFile: $0) } }

    public func check() async {
        guard state != .checking, state != .downloading else { return }
        guard let verifier else { state = .unverifiable; return } // no network at all without a key
        state = .checking
        defaults.set(now(), forKey: Self.lastCheckKey)
        do {
            guard let found = try await newestEligibleRelease() else { state = .upToDate(currentVersion); return }
            let (release, tagVersion) = found
            // No fallback to an older release when the newest eligible one has no usable manifest: silently offering
            // the older one would hide the newest (possibly security) release, which is what the floor guards against.
            let manifestURL = try Self.assetURL(release, Self.manifestAsset)
            let signatureURL = try Self.assetURL(release, Self.signatureAsset)
            let data = try await fetch(manifestURL)
            let signature = try await fetch(signatureURL)
            guard data.count <= 1 << 20, signature.count <= 4096 else { throw UpdateError.malformedManifest("too large") }
            let m = try verifier.verifyManifest(data, signature: String(decoding: signature, as: UTF8.self))
            // A validly signed older manifest attached to a newer tag must not pass (checked before the floor records it).
            guard try SemanticVersion(m.version) == tagVersion else {
                throw ReleaseError.versionMismatch(tag: tagVersion.description, manifest: m.version)
            }
            var stored = lastAccepted
            let policy = UpdatePolicy(currentVersion: currentVersion, includePrereleases: includePrereleases,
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

    /// The daily background check: when automatic checks are on, nothing is in progress and the last check is a day
    /// old, checks and downloads a found update quietly. Returns true when a verified update is ready to install;
    /// otherwise the state is back to idle (failures stay silent, the next day tries again).
    public func checkIfDue() async -> Bool {
        guard defaults.object(forKey: Self.automaticChecksKey) as? Bool ?? true, state == .idle else { return false }
        if let last = defaults.object(forKey: Self.lastCheckKey) as? Date, now().timeIntervalSince(last) < Self.checkInterval,
           last <= now() { return false } // a clock set back doesn't block checks forever
        await check()
        if case .available = state { await download() }
        if case .downloaded = state { return true }
        reset()
        return false
    }

    /// Version and release notes of the update found by the last `check()` (nil after `reset()`).
    public var offered: (version: String, notes: String)? { manifest.map { ($0.version, $0.releaseNotes) } }

    /// The highest eligible release newer than the running version (nil: up to date). Drafts are always ignored;
    /// stable builds see only stable releases, beta builds (or the opt-in) also GitHub pre-releases. All pages are read
    /// because the API sorts by creation date, not version.
    func newestEligibleRelease() async throws -> (Release, SemanticVersion)? {
        let running = try SemanticVersion(currentVersion)
        let prereleases = includePrereleases
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        var best: (Release, SemanticVersion)?
        // shortcut: reads at most maxPages × perPage (150) releases, raise maxPages if the project ever has more.
        for page in 1...Self.maxPages {
            var c = URLComponents(url: Self.releasesAPI, resolvingAgainstBaseURL: false)!
            c.queryItems = [URLQueryItem(name: "per_page", value: "\(Self.perPage)"), URLQueryItem(name: "page", value: "\(page)")]
            let data = try await fetch(c.url!)
            guard data.count <= 1 << 20, let list = try? decoder.decode([Release].self, from: data) else {
                throw ReleaseError.malformedReleaseList
            }
            for r in list where !r.draft {
                // Unparseable tags are skipped; a stable build also skips a SemVer-prerelease tag not flagged as one.
                guard let v = try? SemanticVersion(r.tagName), prereleases || (!r.prerelease && !v.isPrerelease) else { continue }
                if v > running, best.map({ v > $0.1 }) ?? true { best = (r, v) }
            }
            if list.count < Self.perPage { break }
        }
        return best
    }

    static func assetURL(_ release: Release, _ name: String) throws -> URL {
        guard let url = release.assets.first(where: { $0.name == name })?.browserDownloadUrl else {
            throw ReleaseError.incomplete(release.tagName)
        }
        guard url.scheme?.lowercased() == "https", url.port == nil, url.user == nil,
              let host = url.host?.lowercased(), assetHosts.contains(host) else { throw ReleaseError.untrustedAssetURL }
        return url
    }

    /// Streams the artifact of the verified manifest into a private directory, aborting once it exceeds the signed
    /// size, then checks size and SHA-256. Any failure, cancellation included, deletes the directory.
    public func download() async {
        guard case .available = state, let manifest, let verifier else { return }
        state = .downloading
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("Keyloom-update-\(UUID().uuidString)")
        do {
            try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
            // Name from the validated version, never from the URL's last path component ("..", odd characters).
            let ext = manifest.url.pathExtension.lowercased() == "dmg" ? "dmg" : "zip"
            let file = dir.appendingPathComponent("Keyloom-\(try SemanticVersion(manifest.version)).\(ext)")
            // Verifies the exact file the user is shown and makes it read-only (0400).
            if let downloader {
                let local = try await downloader(manifest.url)
                defer { try? FileManager.default.removeItem(at: local) }
                try await verifier.receiveArtifact(FileHandle(forReadingFrom: local).bytes, to: file, against: manifest)
            } else {
                try await Self.streamArtifact(manifest, to: file, verifier: verifier)
            }
            state = .downloaded(file)
        } catch {
            try? FileManager.default.removeItem(at: dir)
            state = .failed(Self.describe(error))
        }
    }

    public func reset() { state = .idle; manifest = nil }

    static func describe(_ error: Error) -> String {
        if let e = error as? ReleaseError {
            switch e {
            case .http(403), .http(429): return "GitHub's limit for update checks was reached (about 60 per hour). Try again later."
            case .http(let status): return "GitHub answered with HTTP status \(status). Try again later."
            case .malformedReleaseList: return "GitHub's release list couldn't be read. Nothing was downloaded."
            case .incomplete: return "The update information for the newest release is incomplete (manifest or signature missing). Nothing was downloaded."
            case .untrustedAssetURL: return "The update information points outside GitHub. Nothing was downloaded."
            case let .versionMismatch(tag, manifest): return "The signed update information (\(manifest)) doesn't match release \(tag). Nothing was downloaded."
            }
        }
        switch error as? UpdateError {
        case .badSignature?, .invalidSignatureEncoding?: return "The update information isn't signed by Keyloom's key. Nothing was downloaded."
        case .hashMismatch?, .sizeMismatch?, .tooLarge?: return "The download doesn't match the signed checksum and was deleted."
        case .insecureURL?: return "The update points to an insecure address. Nothing was downloaded."
        case .expired?: return "The update information has expired (possibly an old copy replayed). Nothing was downloaded."
        case .staleManifest?: return "The update information is older than what this Mac has already seen (possibly an old copy replayed). Nothing was downloaded."
        case let e?: return "The update information is invalid (\(e))."
        case nil: return error is CancellationError ? "The download was cancelled." : error.localizedDescription
        }
    }

    /// Release list pages, manifest and signature: streamed with a 1 MiB cap (check() then applies the 4 KiB signature cap).
    public nonisolated static let urlSessionFetch: Fetcher = { url in
        let (bytes, response) = try await URLSession.shared.bytes(from: url)
        defer { bytes.task.cancel() } // stops the transfer on early exit; a no-op once complete
        guard let status = (response as? HTTPURLResponse)?.statusCode else { throw URLError(.badServerResponse) }
        guard status == 200 else { throw ReleaseError.http(status) }
        do { return try await UpdateDownload.collect(bytes, limit: 1 << 20) }
        catch UpdateError.tooLarge { throw UpdateError.malformedManifest("too large") } // same error as check()'s own cap
    }

    nonisolated static func streamArtifact(_ manifest: UpdateManifest, to file: URL, verifier: UpdateVerifier) async throws {
        let (bytes, response) = try await URLSession.shared.bytes(from: manifest.url)
        defer { bytes.task.cancel() } // oversize, cancellation or error: stop the transfer
        guard (response as? HTTPURLResponse)?.statusCode == 200 else { throw URLError(.badServerResponse) }
        try await verifier.receiveArtifact(bytes, to: file, against: manifest)
    }
}

private extension ProcessInfo {
    /// `running` ≥ `minimum`.
    static func compare(_ running: OperatingSystemVersion, _ minimum: SemanticVersion) -> Bool {
        (running.majorVersion, running.minorVersion, running.patchVersion) >= (minimum.major, minimum.minor, minimum.patch)
    }
}
