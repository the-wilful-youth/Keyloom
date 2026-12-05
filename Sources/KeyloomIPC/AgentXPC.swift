import Foundation
import Security

/// Typed commands the app may send to the agent over XPC. Deliberately small: no keystrokes or buffer contents, no
/// snippet data (that goes through the database), no file paths, no shell. Replies are plain values.
@objc public protocol AgentXPC {
    /// Live state: snippets in the current index, reload generation, permission preflights (as seen by the agent, which
    /// is the TCC holder), and whether expansion is paused.
    func status(reply: @escaping (_ snippetCount: Int, _ generation: Int, _ listen: Bool, _ post: Bool, _ paused: Bool) -> Void)
    /// Pauses or resumes matching. Runtime only: a restarted agent starts unpaused.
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

    /// Keyloom.app/Contents/Library/LoginItems/KeyloomAgent.app → Keyloom.app, if the agent is embedded there.
    public static func enclosingApp(ofAgent agentBundle: URL) -> URL? {
        let app = agentBundle.deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
            .deletingLastPathComponent()
        return Bundle(url: app)?.bundleIdentifier == "com.keyloom.app" ? app : nil
    }

    /// The embedded agent bundle of a Keyloom.app.
    public static func embeddedAgent(inApp app: URL) -> URL {
        app.appendingPathComponent("Contents/Library/LoginItems/KeyloomAgent.app")
    }
}
