import Foundation
import ServiceManagement

/// Login-item registration and launchd control of the agent. Used by Keyloom.app and the `keyloom` CLI, never by the
/// agent itself (the agent stays free of ServiceManagement).
public enum AgentService {
    public static let label = "com.keyloom.agent"
    public static let plistName = "com.keyloom.agent.plist"
    public static let appBundleID = "com.keyloom.app"

    /// SMAppService locates the plist through `Bundle.main`, so registration works only from an executable inside
    /// Keyloom.app (the app itself, or the CLI at Keyloom.app/Contents/MacOS/keyloom).
    public static var isInsideAppBundle: Bool { Bundle.main.bundleIdentifier == appBundleID }

    static var service: SMAppService { .agent(plistName: plistName) }

    public static var status: SMAppService.Status { service.status }

    public static func describe(_ s: SMAppService.Status) -> String {
        switch s {
        case .notRegistered: return "not enabled at login"
        case .enabled: return "enabled at login"
        case .requiresApproval: return "waiting for approval in System Settings → General → Login Items"
        // SMAppService also reports notFound for an agent that was never registered, not only for a missing plist.
        case .notFound: return "not registered (or Keyloom.app is incomplete)"
        @unknown default: return "unknown (\(s.rawValue))"
        }
    }

    /// Registers the LaunchAgent; launchd starts it now (RunAtLoad) and at every login. Idempotent.
    public static func enable() throws {
        if status != .enabled { try service.register() }
    }

    /// Unregisters: launchd stops the agent and won't start it at login any more.
    public static func disable() throws {
        if status == .enabled || status == .requiresApproval { try service.unregister() }
    }

    public static func openLoginItemsSettings() { SMAppService.openSystemSettingsLoginItems() }

    // MARK: launchd control of the registered job

    static var target: String { "gui/\(getuid())/\(label)" }

    /// Whether launchd has the job loaded (registered and enabled), independent of whether it is running.
    public static var isLoaded: Bool { launchctl(["print", target]).status == 0 }

    /// Starts the job if it isn't running (e.g. after a permission grant, since exit 77 isn't restarted). A user start
    /// clears the crash-loop history, so a stopped-after-crashes agent gets a fresh set of attempts.
    @discardableResult public static func start() -> (status: Int32, output: String) {
        clearCrashLoop()
        return launchctl(["kickstart", target])
    }

    /// Kills and restarts the job.
    @discardableResult public static func restart() -> (status: Int32, output: String) {
        clearCrashLoop()
        return launchctl(["kickstart", "-k", target])
    }

    // MARK: crash-loop state (written by the agent, see StartHistory)

    static var supportDirectory: URL {
        FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent("Library/Application Support/Keyloom")
    }

    /// True if the agent last stopped itself because launchd kept restarting it after crashes.
    public static var stoppedAfterCrashLoop: Bool {
        FileManager.default.fileExists(atPath: supportDirectory.appendingPathComponent("agent-crash-loop").path)
    }

    public static func clearCrashLoop() {
        for name in ["agent-starts", "agent-crash-loop"] {
            try? FileManager.default.removeItem(at: supportDirectory.appendingPathComponent(name))
        }
    }

    /// Graceful stop (SIGTERM → clean exit 0). KeepAlive restarts only crashes, so it stays stopped until the next
    /// login, `start`, or Keyloom.app launch.
    @discardableResult public static func stop() -> (status: Int32, output: String) { launchctl(["kill", "SIGTERM", target]) }

    static func launchctl(_ args: [String]) -> (status: Int32, output: String) {
        let p = Process()
        p.executableURL = URL(fileURLWithPath: "/bin/launchctl")
        p.arguments = args
        let out = Pipe()
        p.standardOutput = out
        p.standardError = out
        guard (try? p.run()) != nil else { return (-1, "cannot run launchctl") }
        let data = out.fileHandleForReading.readDataToEndOfFile()
        p.waitUntilExit()
        return (p.terminationStatus, String(decoding: data, as: UTF8.self))
    }
}
