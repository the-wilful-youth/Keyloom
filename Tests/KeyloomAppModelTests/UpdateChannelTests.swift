import CryptoKit
import Foundation
import Testing
@testable import KeyloomAppModel

// Release discovery through the GitHub Releases API (docs/development/updates.md "Channels"). No real network: a fake fetcher
// serves the API pages and the assets.

/// One release in the fake API. nil manifest/signature: that asset is missing.
struct FakeRelease {
    var tag: String
    var prerelease = false
    var draft = false
    var manifest: Data?
    var signature: Data?
    var host = "github.com"
}

/// Serves `releases` (newest first) as API pages of `UpdateChecker.perPage`, and their assets by URL.
func fakeGitHub(_ releases: [FakeRelease], requested: @escaping @Sendable (URL) -> Void = { _ in }) -> UpdateChecker.Fetcher {
    var assets: [URL: Data] = [:]
    let json: [[String: Any]] = releases.map { r in
        var list: [[String: Any]] = []
        for (name, data) in [("manifest.json", r.manifest), ("manifest.json.sig", r.signature)] {
            guard let data else { continue }
            let url = URL(string: "https://\(r.host)/the-wilful-youth/Keyloom/releases/download/\(r.tag)/\(name)")!
            assets[url] = data
            list.append(["name": name, "browser_download_url": url.absoluteString, "size": data.count])
        }
        return ["tag_name": r.tag, "draft": r.draft, "prerelease": r.prerelease, "assets": list, "body": "notes"]
    }
    let pages = stride(from: 0, to: max(json.count, 1), by: UpdateChecker.perPage).map {
        try! JSONSerialization.data(withJSONObject: Array(json[$0..<min($0 + UpdateChecker.perPage, json.count)]))
    }
    let served = assets
    return { url in
        requested(url)
        if url.host == "api.github.com" {
            let page = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems?.first { $0.name == "page" }?.value
            let i = (page.flatMap(Int.init) ?? 1) - 1
            return pages.indices.contains(i) ? pages[i] : Data("[]".utf8)
        }
        guard let data = served[url] else { throw UpdateChecker.ReleaseError.http(404) }
        return data
    }
}

/// One release whose tag and pre-release flag follow the manifest's own version (for tests about the manifest itself).
func singleRelease(manifest: Data, signature: Data) -> UpdateChecker.Fetcher {
    guard let version = (try? JSONSerialization.jsonObject(with: manifest) as? [String: Any])?["version"] as? String
    else { return fakeGitHub([]) }
    return fakeGitHub([FakeRelease(tag: "v" + version, prerelease: version.contains("-"), manifest: manifest, signature: signature)])
}

private let key = Curve25519.Signing.PrivateKey()
private let zip = Data("zip".utf8)

private func signed(_ version: String) -> (Data, Data) {
    let hash = SHA256.hash(data: zip).map { String(format: "%02x", $0) }.joined()
    let m = Data("""
        {"version":"\(version)","build":1,"minimumSystemVersion":"14.0","url":"https://example.com/k.zip",\
        "sha256":"\(hash)","size":\(zip.count),"releaseNotes":"","publishedAt":"2026-12-01T00:00:00Z"}
        """.utf8)
    return (m, Data(try! key.signature(for: m).base64EncodedString().utf8))
}

/// A complete release (signed manifest whose version equals the tag); pre-release flag from the version.
private func release(_ version: String, draft: Bool = false) -> FakeRelease {
    let (m, s) = signed(version)
    return FakeRelease(tag: "v" + version, prerelease: version.contains("-"), draft: draft, manifest: m, signature: s)
}

@MainActor
private func check(running: String, optIn: Bool? = nil, _ fetch: @escaping UpdateChecker.Fetcher) async -> UpdateChecker.State {
    let d = UserDefaults(suiteName: "keyloom-test-\(UUID().uuidString)")!
    if let optIn { d.set(optIn, forKey: UpdateChecker.includePrereleasesKey) }
    let u = UpdateChecker(publicKeyFile: key.publicKey.rawRepresentation.base64EncodedString(), currentVersion: running,
                          systemVersion: OperatingSystemVersion(majorVersion: 15, minorVersion: 0, patchVersion: 0),
                          defaults: d, now: { ISO8601DateFormatter().date(from: "2026-12-02T00:00:00Z")! }, fetch: fetch)
    await u.check()
    return u.state
}

private func failure(_ s: UpdateChecker.State) -> String? { if case .failed(let m) = s { m } else { nil } }

@MainActor @Test func stableBuildIgnoresPrereleases() async {
    let api = fakeGitHub([release("1.2.0-beta.1"), release("1.1.0"), release("1.0.0")])
    #expect(await check(running: "1.0.0", api) == .available(version: "1.1.0", notes: ""))
    #expect(await check(running: "1.1.0", api) == .upToDate("1.1.0"))
    #expect(await check(running: "1.1.0", optIn: true, api) == .available(version: "1.2.0-beta.1", notes: ""))
    // A SemVer-prerelease tag not flagged as pre-release still isn't offered to stable builds.
    var unflagged = release("1.3.0-rc.1"); unflagged.prerelease = false
    #expect(await check(running: "1.1.0", fakeGitHub([unflagged, release("1.1.0")])) == .upToDate("1.1.0"))
}

@MainActor @Test func betaBuildPicksTheNewestPrerelease() async {
    let api = fakeGitHub([release("1.0.0-beta.1"), release("1.0.0-beta.3"), release("1.0.0-beta.2"), release("0.9.0")])
    #expect(await check(running: "1.0.0-beta.1", api) == .available(version: "1.0.0-beta.3", notes: ""))
    #expect(await check(running: "1.0.0-beta.1", optIn: false, api) == .upToDate("1.0.0-beta.1")) // explicit opt-out wins
}

@MainActor @Test func prereleaseOrderingFollowsSemVer() async {
    for (older, newer) in [("1.0.0-beta.1", "1.0.0-beta.2"), ("1.0.0-beta.9", "1.0.0-rc.1"), ("1.0.0-rc.1", "1.0.0"),
                           ("1.0.0-beta.2", "1.0.0-beta.10")] {
        let api = fakeGitHub([release(older), release(newer)].shuffled())
        #expect(await check(running: "0.9.0-beta.1", api) == .available(version: newer, notes: ""), "\(older) < \(newer)")
    }
}

@MainActor @Test func betaIsPromotedToTheStableRelease() async {
    let api = fakeGitHub([release("1.0.0"), release("1.0.0-beta.2"), release("1.0.0-beta.1")])
    #expect(await check(running: "1.0.0-beta.2", api) == .available(version: "1.0.0", notes: ""))
}

@MainActor @Test func downgradeOrEqualIsNotOffered() async {
    let api = fakeGitHub([release("1.0.0"), release("0.9.0")])
    #expect(await check(running: "1.0.0", api) == .upToDate("1.0.0"))
    #expect(await check(running: "1.1.0", api) == .upToDate("1.1.0"))
    #expect(await check(running: "1.0.0", fakeGitHub([])) == .upToDate("1.0.0")) // no releases at all
}

@MainActor @Test func draftsAreIgnored() async {
    let api = fakeGitHub([release("2.0.0", draft: true), release("2.0.0-beta.1", draft: true), release("1.1.0")])
    #expect(await check(running: "1.0.0", optIn: true, api) == .available(version: "1.1.0", notes: ""))
}

@MainActor @Test func paginationFindsAStableReleaseOnALaterPageAndStaysBounded() async {
    // Page 1: 30 newer-created betas; page 2: the stable release with the highest version.
    let betas = (1...UpdateChecker.perPage).map { release("1.0.0-beta.\($0)") }
    #expect(await check(running: "1.0.0-beta.1", fakeGitHub(betas + [release("1.0.0")])) == .available(version: "1.0.0", notes: ""))

    final class Pages: @unchecked Sendable { var n = 0 }
    let pages = Pages()
    let many = (1...(UpdateChecker.perPage * 7)).map { FakeRelease(tag: "v0.0.\($0)", manifest: nil) }
    _ = await check(running: "1.0.0", fakeGitHub(many) { if $0.host == "api.github.com" { pages.n += 1 } })
    #expect(pages.n == UpdateChecker.maxPages)
}

@MainActor @Test func missingManifestAssetReportsIncompleteInsteadOfAnOlderRelease() async {
    var bare = release("1.2.0"); bare.signature = nil
    let state = await check(running: "1.0.0", fakeGitHub([bare, release("1.1.0")]))
    #expect(failure(state)?.contains("incomplete") == true, "\(state)")
}

@MainActor @Test func manifestVersionMustEqualTheTag() async {
    let (m, s) = signed("1.1.0") // validly signed, but attached to a newer tag
    let state = await check(running: "1.0.0", fakeGitHub([FakeRelease(tag: "v1.2.0", manifest: m, signature: s)]))
    #expect(failure(state)?.contains("doesn't match") == true, "\(state)")
}

@MainActor @Test func invalidSignatureIsRejected() async {
    let (m, _) = signed("1.1.0")
    let forged = Data(try! Curve25519.Signing.PrivateKey().signature(for: m).base64EncodedString().utf8)
    let state = await check(running: "1.0.0", fakeGitHub([FakeRelease(tag: "v1.1.0", manifest: m, signature: forged)]))
    #expect(failure(state)?.contains("signed") == true, "\(state)")
}

@MainActor @Test func malformedReleaseListIsRejected() async {
    for body in ["not json", "{\"message\":\"Not Found\"}", "[{\"tag_name\":1}]"] {
        let state = await check(running: "1.0.0") { _ in Data(body.utf8) }
        #expect(failure(state)?.contains("release list") == true, "\(body): \(state)")
    }
}

@MainActor @Test func rateLimitAndHTTPErrorsAreExplained() async {
    for status in [403, 429] {
        let state = await check(running: "1.0.0") { _ in throw UpdateChecker.ReleaseError.http(status) }
        #expect(failure(state)?.contains("limit") == true, "\(status): \(state)")
    }
    #expect(failure(await check(running: "1.0.0") { _ in throw UpdateChecker.ReleaseError.http(500) })?.contains("500") == true)
}

@MainActor @Test func assetHostOutsideGitHubIsRejected() async {
    final class Seen: @unchecked Sendable { var urls: [URL] = [] }
    let seen = Seen()
    var evil = release("1.1.0"); evil.host = "example.com"
    let state = await check(running: "1.0.0", fakeGitHub([evil]) { seen.urls.append($0) })
    #expect(failure(state)?.contains("outside GitHub") == true, "\(state)")
    #expect(seen.urls.allSatisfy { $0.host == "api.github.com" }) // nothing fetched from the foreign host
}
