// Manual, user-initiated update verification. No networking here: the app fetches the manifest, its detached
// signature and the artifact only when the user clicks "Check for Updates", then hands the bytes to this module.
// Trust chain: Ed25519 signature over the exact manifest bytes -> manifest pins artifact SHA-256 + size.
import CryptoKit
import Foundation

public struct UpdateManifest: Codable, Equatable, Sendable {
    public var version: String              // semantic version, e.g. "1.2.0"
    public var build: Int                   // CFBundleVersion
    public var minimumSystemVersion: String // e.g. "14.0"
    public var url: URL                     // artifact download (https)
    public var sha256: String               // lowercase hex of the artifact
    public var size: Int                    // artifact byte count
    public var releaseNotes: String
    public var publishedAt: Date
    /// Optional: after this instant the manifest is refused (limits how long a stale manifest can be replayed).
    public var expiresAt: Date?

    public init(version: String, build: Int, minimumSystemVersion: String, url: URL, sha256: String, size: Int,
                releaseNotes: String, publishedAt: Date, expiresAt: Date? = nil) {
        self.version = version; self.build = build; self.minimumSystemVersion = minimumSystemVersion
        self.url = url; self.sha256 = sha256; self.size = size; self.releaseNotes = releaseNotes
        self.publishedAt = publishedAt; self.expiresAt = expiresAt
    }

    public static let decoder: JSONDecoder = { let d = JSONDecoder(); d.dateDecodingStrategy = .iso8601; return d }()
    public static let encoder: JSONEncoder = {
        let e = JSONEncoder(); e.dateEncodingStrategy = .iso8601; e.outputFormatting = [.prettyPrinted, .sortedKeys]
        return e
    }()
}

public enum UpdateError: Error, Equatable, Sendable {
    case noPublicKey                       // placeholder key: updates are unverifiable, offer the releases page only
    case invalidPublicKey
    case invalidSignatureEncoding
    case badSignature                      // tampered manifest or wrong key
    case malformedManifest(String)
    case insecureURL
    case invalidVersion(String)
    case sizeMismatch(expected: Int, actual: Int)
    case hashMismatch(expected: String, actual: String)
    case expired(Date)                     // signed, but past its expiresAt
    case staleManifest                     // signed, but older than a manifest accepted before (replay/rollback)
}

/// Semantic version (MAJOR.MINOR.PATCH, optional `-prerelease`; build metadata after `+` is ignored).
public struct SemanticVersion: Comparable, Sendable, CustomStringConvertible {
    public let major: Int, minor: Int, patch: Int
    public let prerelease: [String]

    public init(_ string: String) throws {
        var s = Substring(string.trimmingCharacters(in: .whitespaces))
        if s.first == "v" { s = s.dropFirst() }
        s = s.split(separator: "+", maxSplits: 1, omittingEmptySubsequences: false).first ?? ""
        let parts = s.split(separator: "-", maxSplits: 1, omittingEmptySubsequences: false)
        let core = parts[0].split(separator: ".", omittingEmptySubsequences: false).map { Int($0) }
        guard (1...3).contains(core.count), core.allSatisfy({ ($0 ?? -1) >= 0 }) else {
            throw UpdateError.invalidVersion(string)
        }
        let n = core.map { $0! } + Array(repeating: 0, count: 3 - core.count)
        major = n[0]; minor = n[1]; patch = n[2]
        prerelease = parts.count > 1 ? parts[1].split(separator: ".", omittingEmptySubsequences: false).map(String.init) : []
        // SemVer §9: identifiers are non-empty [0-9A-Za-z-]. Also keeps "/" and ".." out of names derived from versions.
        guard prerelease.allSatisfy({ !$0.isEmpty && $0.allSatisfy { $0.isASCII && ($0.isLetter || $0.isNumber || $0 == "-") } })
        else { throw UpdateError.invalidVersion(string) }
        if parts.count > 1, prerelease.isEmpty { throw UpdateError.invalidVersion(string) }
    }

    public var isPrerelease: Bool { !prerelease.isEmpty }

    public var description: String {
        "\(major).\(minor).\(patch)" + (prerelease.isEmpty ? "" : "-" + prerelease.joined(separator: "."))
    }

    public static func == (a: Self, b: Self) -> Bool {
        (a.major, a.minor, a.patch) == (b.major, b.minor, b.patch) && a.prerelease == b.prerelease
    }

    // SemVer 2.0 §11: a release outranks its prereleases; numeric identifiers compare numerically and sort first.
    public static func < (a: Self, b: Self) -> Bool {
        if (a.major, a.minor, a.patch) != (b.major, b.minor, b.patch) {
            return (a.major, a.minor, a.patch) < (b.major, b.minor, b.patch)
        }
        switch (a.prerelease.isEmpty, b.prerelease.isEmpty) {
        case (true, _): return false
        case (false, true): return true
        default: break
        }
        for (x, y) in zip(a.prerelease, b.prerelease) where x != y {
            switch (Int(x), Int(y)) {
            case let (i?, j?): return i < j
            case (_?, nil): return true
            case (nil, _?): return false
            default: return x < y
            }
        }
        return a.prerelease.count < b.prerelease.count
    }
}

public struct UpdateVerifier: Sendable {
    public let publicKey: Curve25519.Signing.PublicKey

    public init(publicKey: Curve25519.Signing.PublicKey) { self.publicKey = publicKey }

    /// Accepts the contents of Packaging/update-public-key.txt: base64 raw 32-byte key; `#` lines are comments.
    /// Throws `.noPublicKey` for the placeholder so the app falls back to "open releases page".
    public init(publicKeyFile text: String) throws {
        let body = text.split(whereSeparator: \.isNewline)
            .map { $0.trimmingCharacters(in: .whitespaces) }
            .filter { !$0.isEmpty && !$0.hasPrefix("#") }
        guard let line = body.first, line != "PLACEHOLDER" else { throw UpdateError.noPublicKey }
        guard let raw = Data(base64Encoded: line), let key = try? Curve25519.Signing.PublicKey(rawRepresentation: raw)
        else { throw UpdateError.invalidPublicKey }
        publicKey = key
    }

    /// Verifies the detached signature (base64 of the raw 64-byte Ed25519 signature) over the exact manifest bytes,
    /// then decodes. Nothing in the manifest is trusted before the signature check passes.
    public func verifyManifest(_ data: Data, signature: String) throws -> UpdateManifest {
        guard let sig = Data(base64Encoded: signature.trimmingCharacters(in: .whitespacesAndNewlines)), sig.count == 64
        else { throw UpdateError.invalidSignatureEncoding }
        guard publicKey.isValidSignature(sig, for: data) else { throw UpdateError.badSignature }
        let m: UpdateManifest
        do { m = try UpdateManifest.decoder.decode(UpdateManifest.self, from: data) }
        catch { throw UpdateError.malformedManifest(String(describing: error)) }
        guard m.url.scheme?.lowercased() == "https" else { throw UpdateError.insecureURL }
        guard m.size > 0, m.sha256.utf8.count == 64, m.sha256.allSatisfy({ $0.isASCII && $0.isHexDigit }) else {
            throw UpdateError.malformedManifest("size or sha256 invalid")
        }
        _ = try SemanticVersion(m.version)
        return m
    }

    /// True when the signed manifest is strictly newer than the running version.
    public func isNewer(_ manifest: UpdateManifest, than current: String) throws -> Bool {
        try SemanticVersion(manifest.version) > SemanticVersion(current)
    }

    /// Checks a downloaded artifact against the signed manifest (size first: cheap, and stops oversized downloads).
    /// Size and hash come from one open descriptor, so the bytes hashed are the bytes of the file the caller then
    /// shows the user (no stat-then-open race on the path).
    public func verifyArtifact(at url: URL, against manifest: UpdateManifest) throws {
        let handle = try FileHandle(forReadingFrom: url)
        defer { try? handle.close() }
        let size = Int(try handle.seekToEnd())
        guard size == manifest.size else { throw UpdateError.sizeMismatch(expected: manifest.size, actual: size) }
        try handle.seek(toOffset: 0)
        var hasher = SHA256()
        var read = 0
        while let chunk = try handle.read(upToCount: 1 << 20), !chunk.isEmpty, read <= size {
            hasher.update(data: chunk); read += chunk.count
        }
        guard read == size else { throw UpdateError.sizeMismatch(expected: manifest.size, actual: read) } // grew/shrank
        let actual = hasher.finalize().map { String(format: "%02x", $0) }.joined()
        guard actual == manifest.sha256.lowercased() else {
            throw UpdateError.hashMismatch(expected: manifest.sha256.lowercased(), actual: actual)
        }
    }
}

/// The newest manifest accepted so far on one channel; persisted by the app (UpdateChecker) between checks.
public struct UpdateRecord: Codable, Equatable, Sendable {
    public var version: String
    public var publishedAt: Date
    public init(version: String, publishedAt: Date) { self.version = version; self.publishedAt = publishedAt }
}

/// Pure replay/freeze/downgrade/channel rules, applied to a manifest whose signature already verified.
public struct UpdatePolicy: Sendable {
    public enum Channel: String, Codable, Sendable { case stable, prerelease }
    public enum Decision: Equatable, Sendable {
        case offer          // newer than the running app, on an allowed channel
        case notNewer       // valid, nothing to offer
        case ignoredPrerelease
    }

    public var currentVersion: String
    public var includePrereleases: Bool
    /// Newest accepted manifest per channel. Channels are tracked apart so a beta published after a stable release
    /// doesn't make that stable manifest look stale once the user leaves the beta channel.
    public var lastAccepted: [Channel: UpdateRecord]
    public var now: Date

    public init(currentVersion: String, includePrereleases: Bool = false, lastAccepted: [Channel: UpdateRecord] = [:],
                now: Date = Date()) {
        self.currentVersion = currentVersion; self.includePrereleases = includePrereleases
        self.lastAccepted = lastAccepted; self.now = now
    }

    public static func channel(of m: UpdateManifest) throws -> Channel {
        try SemanticVersion(m.version).isPrerelease ? .prerelease : .stable
    }

    /// Throws `.expired` / `.staleManifest` for manifests that must not be trusted (the caller shows an error and
    /// must not record them). Otherwise returns the decision and the record to persist (nil = keep the stored one).
    public func evaluate(_ m: UpdateManifest) throws -> (Decision, record: UpdateRecord?) {
        if let expiry = m.expiresAt, expiry <= now { throw UpdateError.expired(expiry) }
        let channel = try Self.channel(of: m)
        if channel == .prerelease, !includePrereleases { return (.ignoredPrerelease, nil) }
        let last = lastAccepted[channel]
        if let last, m.publishedAt < last.publishedAt { throw UpdateError.staleManifest }
        let record = (last == nil || m.publishedAt > last!.publishedAt) ? UpdateRecord(version: m.version, publishedAt: m.publishedAt) : nil
        let newer = try SemanticVersion(m.version) > SemanticVersion(currentVersion)
        return (newer ? .offer : .notNewer, record)
    }
}
