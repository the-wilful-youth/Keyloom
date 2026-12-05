import CommonCrypto
import Foundation
import Security

/// Typed commands the app may send to the agent over XPC. Deliberately small: no keystrokes or buffer contents, no
/// snippet data (that goes through the database), no file paths, no shell. Replies are plain values.
@objc public protocol AgentXPC {
    /// Live state: snippets in the current index, reload generation, permission preflights (as seen by the agent, which
    /// is the TCC holder), and whether expansion is paused.
    func status(reply: @escaping (_ snippetCount: Int, _ generation: Int, _ listen: Bool, _ post: Bool, _ paused: Bool,
                                  _ agentVersion: String) -> Void)
    /// Pauses or resumes matching. Persisted by the agent, so it survives restarts.
    func setPaused(_ paused: Bool, reply: @escaping (_ paused: Bool) -> Void)
    /// Asks macOS for PostEvent access on the agent's behalf. Sent only from an explicit onboarding button; the agent
    /// never requests it on its own.
    func requestPostEventAccess(reply: @escaping (_ granted: Bool) -> Void)
}

public enum AgentIPC {
    /// Advertised in the LaunchAgent plist (`MachServices`), so it exists only for the launchd-managed agent.
    public static let machServiceName = "com.keyloom.agent.xpc"
    /// Upper bound on simultaneous app connections the agent accepts; requests are tiny and connections short-lived.
    public static let maxConnections = 4
    public static let requestTimeout: TimeInterval = 2

    public static func interface() -> NSXPCInterface { NSXPCInterface(with: AgentXPC.self) }

    /// Designated requirement of the code at `url` as a requirement string. For ad-hoc code it pins the CDHash, so a
    /// peer must be that exact build; for certificate-signed code it is identifier + certificate.
    public static func designatedRequirement(of url: URL) -> String? {
        var code: SecStaticCode?
        guard SecStaticCodeCreateWithPath(url as CFURL, [], &code) == errSecSuccess, let code else { return nil }
        var req: SecRequirement?
        guard SecCodeCopyDesignatedRequirement(code, [], &req) == errSecSuccess, let req else { return nil }
        var text: CFString?
        guard SecRequirementCopyString(req, [], &text) == errSecSuccess, let text else { return nil }
        return text as String
    }

    /// The requirement the agent imposes on app peers (SECURITY_REVIEW S-12). The agent must not simply trust whichever
    /// bundle encloses it: a copied, permission-holding agent inside an impostor app would otherwise accept that app.
    /// - Team-signed agent (Apple Development / Developer ID): the app must be `com.keyloom.app` signed by the same team.
    /// - Otherwise-certificate-signed agent (e.g. a project self-signed certificate): same leaf certificate + identifier.
    /// - Ad-hoc agent: no certificate exists to pin, so this falls back to the enclosing app's designated requirement
    ///   (its CDHash). Residual risk documented: an ad-hoc agent copied into an impostor bundle still trusts that bundle.
    public static func appPeerRequirement(agent agentBundle: URL, app: URL) -> String? {
        var code: SecStaticCode?
        guard SecStaticCodeCreateWithPath(agentBundle as CFURL, [], &code) == errSecSuccess, let code else { return nil }
        var info: CFDictionary?
        guard SecCodeCopySigningInformation(code, SecCSFlags(rawValue: kSecCSSigningInformation), &info) == errSecSuccess,
              let dict = info as? [String: Any] else { return nil }
        if let team = dict[kSecCodeInfoTeamIdentifier as String] as? String, !team.isEmpty,
           team.allSatisfy({ $0.isASCII && ($0.isLetter || $0.isNumber) }) {
            return "anchor apple generic and certificate leaf[subject.OU] = \"\(team)\" and identifier \"com.keyloom.app\""
        }
        if let certs = dict[kSecCodeInfoCertificates as String] as? [SecCertificate], let leaf = certs.first {
            let der = SecCertificateCopyData(leaf) as Data
            var digest = [UInt8](repeating: 0, count: Int(CC_SHA1_DIGEST_LENGTH))
            der.withUnsafeBytes { _ = CC_SHA1($0.baseAddress, CC_LONG(der.count), &digest) }
            let hex = digest.map { String(format: "%02X", $0) }.joined()
            return "certificate leaf = H\"\(hex)\" and identifier \"com.keyloom.app\""
        }
        return designatedRequirement(of: app)
    }

    /// Keyloom.app/Contents/Library/LoginItems/KeyloomAgent.app → Keyloom.app, if the agent is embedded there.
    public static func enclosingApp(ofAgent agentBundle: URL) -> URL? {
        let app = agentBundle.deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
            .deletingLastPathComponent()
        return Bundle(url: app)?.bundleIdentifier == "com.keyloom.app" ? app : nil
    }

    /// Whether the running process `pid` is the same code as the agent bundle on disk (CDHash comparison). After an
    /// update replaces Keyloom.app, a still-running old agent differs, rejects the new app's requirement, and needs a
    /// restart. nil if either signature can't be read. Used only to decide on a restart, never to authenticate.
    public static func runningAgentMatches(pid: Int32, bundle: URL) -> Bool? {
        var running: SecCode?
        guard SecCodeCopyGuestWithAttributes(nil, [kSecGuestAttributePid: pid] as CFDictionary, [], &running) == errSecSuccess,
              let running else { return nil }
        var onDisk: SecStaticCode?
        guard SecStaticCodeCreateWithPath(bundle as CFURL, [], &onDisk) == errSecSuccess, let onDisk else { return nil }
        var runningStatic: SecStaticCode?
        guard SecCodeCopyStaticCode(running, [], &runningStatic) == errSecSuccess, let runningStatic else { return nil }
        func cdhash(_ code: SecStaticCode) -> Data? {
            var info: CFDictionary?
            guard SecCodeCopySigningInformation(code, SecCSFlags(rawValue: kSecCSSigningInformation), &info) == errSecSuccess,
                  let dict = info as? [String: Any] else { return nil }
            return dict[kSecCodeInfoUnique as String] as? Data
        }
        guard let a = cdhash(runningStatic), let b = cdhash(onDisk) else { return nil }
        return a == b
    }

    /// The embedded agent bundle of a Keyloom.app.
    public static func embeddedAgent(inApp app: URL) -> URL {
        app.appendingPathComponent("Contents/Library/LoginItems/KeyloomAgent.app")
    }
}
