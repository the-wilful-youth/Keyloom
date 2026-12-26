import Foundation
import KeyloomIPC
import Security

/// "Install and Relaunch" for a verified update ZIP (docs/development/updates.md "In-app install").
/// The ZIP's checksum is already pinned by the signed manifest; on top of that the new app must be signed by the same
/// certificate as the running one (its designated requirement), app and nested agent alike. That keeps every TCC grant
/// and the agent's XPC pin valid, and means a leaked update key alone can't install anything.
/// The old app goes to the Trash (Put Back rolls back); the first launch of the new app re-registers the agent and
/// restarts an old one (AgentMonitor.recoverFromVersionMismatch), exactly as after a manual upgrade.
public struct UpdateInstaller {
    public struct Failure: Error, Equatable, CustomStringConvertible {
        public let description: String
        init(_ d: String) { description = d }
    }

    /// Checks that `newApp` may replace `currentApp`. Throws to refuse.
    public typealias SignatureCheck = @Sendable (_ newApp: URL, _ currentApp: URL) throws -> Void
    /// Moves the old app out of the way; returns where it went (the Trash by default).
    public typealias Discard = @Sendable (URL) throws -> URL

    let currentApp: URL
    let bundleIdentifier: String
    let checkSignature: SignatureCheck
    let discard: Discard

    public init(currentApp: URL = Bundle.main.bundleURL,
                bundleIdentifier: String = Bundle.main.bundleIdentifier ?? "com.keyloom.app",
                checkSignature: @escaping SignatureCheck = UpdateInstaller.sameSignerCheck,
                discard: @escaping Discard = UpdateInstaller.moveToTrash) {
        self.currentApp = currentApp.standardizedFileURL
        self.bundleIdentifier = bundleIdentifier
        self.checkSignature = checkSignature
        self.discard = discard
    }

    /// nil when the running copy can be replaced in place; otherwise why not (the caller falls back to Show in Finder).
    public var whyNotInstallable: String? {
        let path = currentApp.path
        guard currentApp.pathExtension == "app" else { return "Keyloom isn't running from an app bundle." }
        // Gatekeeper runs a quarantined app from a read-only random path; a disk image is read-only too.
        if path.contains("/AppTranslocation/") || path.hasPrefix("/Volumes/") {
            return "Keyloom is running from a disk image or a temporary location. Move it to Applications first."
        }
        guard FileManager.default.isWritableFile(atPath: currentApp.deletingLastPathComponent().path) else {
            return "You don't have permission to replace Keyloom in \(currentApp.deletingLastPathComponent().path)."
        }
        return nil
    }

    /// Unpacks `zip`, checks the app inside and swaps it in for the running one. Returns the installed app's URL.
    /// On any failure the running app stays where it was and nothing is left next to it.
    @discardableResult
    public func install(zip: URL, expectedVersion: String) throws -> URL {
        if let reason = whyNotInstallable { throw Failure(reason) }
        guard zip.pathExtension.lowercased() == "zip" else { throw Failure("Only ZIP updates can be installed from inside Keyloom.") }
        let work = zip.deletingLastPathComponent().appendingPathComponent("unpacked-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: work) }
        try Self.unzip(zip, to: work)
        let staged = try stagedApp(in: work, expectedVersion: expectedVersion)
        try checkSignature(staged, currentApp)

        // Next to the old app first (a copy if the update folder is on another volume), so the final step is a rename.
        let parent = currentApp.deletingLastPathComponent()
        let incoming = parent.appendingPathComponent(".Keyloom-incoming-\(UUID().uuidString).app")
        do { try FileManager.default.moveItem(at: staged, to: incoming) } catch {
            try? FileManager.default.removeItem(at: incoming)
            throw Failure("Couldn't copy the update next to Keyloom: \(error.localizedDescription)")
        }
        let old: URL
        do { old = try discard(currentApp) } catch {
            try? FileManager.default.removeItem(at: incoming)
            throw Failure("Couldn't move the current Keyloom to the Trash: \(error.localizedDescription)")
        }
        do { try FileManager.default.moveItem(at: incoming, to: currentApp) } catch {
            try? FileManager.default.moveItem(at: old, to: currentApp) // put the running version back
            try? FileManager.default.removeItem(at: incoming)
            throw Failure("Couldn't put the update in place; the current version was restored. \(error.localizedDescription)")
        }
        return currentApp
    }

    /// The single `Keyloom.app` at the top of the archive, with the expected identifier and version.
    func stagedApp(in dir: URL, expectedVersion: String) throws -> URL {
        let items = try FileManager.default.contentsOfDirectory(at: dir, includingPropertiesForKeys: [.isSymbolicLinkKey])
            .filter { $0.lastPathComponent != "__MACOSX" }
        let apps = items.filter { $0.pathExtension == "app" }
        guard apps.count == 1, let app = apps.first, app.lastPathComponent == currentApp.lastPathComponent,
              (try? app.resourceValues(forKeys: [.isSymbolicLinkKey]).isSymbolicLink) != true else {
            throw Failure("The update doesn't contain exactly one \(currentApp.lastPathComponent).")
        }
        guard let info = NSDictionary(contentsOf: app.appendingPathComponent("Contents/Info.plist")) as? [String: Any],
              info["CFBundleIdentifier"] as? String == bundleIdentifier else {
            throw Failure("The app in the update isn't Keyloom.")
        }
        let version = info["KeyloomVersion"] as? String ?? info["CFBundleShortVersionString"] as? String
        guard version == expectedVersion else {
            throw Failure("The app in the update is version \(version ?? "unknown"), not \(expectedVersion).")
        }
        return app
    }

    static func unzip(_ zip: URL, to dir: URL) throws {
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        let p = Process()
        p.executableURL = URL(fileURLWithPath: "/usr/bin/ditto") // keeps signatures, symlinks and extended attributes
        p.arguments = ["-x", "-k", zip.path, dir.path]
        p.standardOutput = FileHandle.nullDevice
        p.standardError = FileHandle.nullDevice
        try p.run()
        p.waitUntilExit()
        guard p.terminationStatus == 0 else { throw Failure("The update couldn't be unpacked.") }
    }

    /// The new app and its nested agent must satisfy the designated requirements of the installed ones (same identifier,
    /// same leaf certificate), with strict validation of all nested code. An ad-hoc or development build has no
    /// certificate to pin, so it refuses and the user installs by hand.
    public static let sameSignerCheck: SignatureCheck = { newApp, currentApp in
        func requirement(_ url: URL) throws -> SecRequirement {
            var req: SecRequirement?
            guard let text = AgentIPC.designatedRequirement(of: url), text.contains("certificate"),
                  SecRequirementCreateWithString(text as CFString, [], &req) == errSecSuccess, let req else {
                throw Failure("This copy of Keyloom isn't release-signed, so updates must be installed by hand.")
            }
            return req
        }
        func check(_ url: URL, _ req: SecRequirement) throws {
            var code: SecStaticCode?
            let flags = SecCSFlags(rawValue: kSecCSCheckAllArchitectures | kSecCSCheckNestedCode | kSecCSStrictValidate)
            guard SecStaticCodeCreateWithPath(url as CFURL, [], &code) == errSecSuccess, let code,
                  SecStaticCodeCheckValidity(code, flags, req) == errSecSuccess else {
                throw Failure("The update isn't signed by the same certificate as this copy of Keyloom. Nothing was installed.")
            }
        }
        try check(newApp, requirement(currentApp))
        try check(AgentIPC.embeddedAgent(inApp: newApp), requirement(AgentIPC.embeddedAgent(inApp: currentApp)))
    }

    public static let moveToTrash: Discard = { url in
        var result: NSURL?
        try FileManager.default.trashItem(at: url, resultingItemURL: &result)
        guard let moved = result as URL? else { throw Failure("The Trash didn't report where the old app went.") }
        return moved
    }

    /// Opens `app` once this process has exited. The caller terminates the app right after.
    public static func relaunch(_ app: URL, after pid: Int32 = ProcessInfo.processInfo.processIdentifier) throws {
        let p = Process()
        p.executableURL = URL(fileURLWithPath: "/bin/sh")
        // Arguments, not interpolation: the path is passed as $2 and never parsed by the shell.
        p.arguments = ["-c", "while /bin/kill -0 \"$1\" 2>/dev/null; do /bin/sleep 0.2; done; exec /usr/bin/open \"$2\"",
                       "sh", String(pid), app.path]
        try p.run()
    }
}
