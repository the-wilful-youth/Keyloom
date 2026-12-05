import Foundation
import Testing
@testable import KeyloomCore

private let repo = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()

private func plist(_ name: String) throws -> [String: Any] {
    let data = try Data(contentsOf: repo.appendingPathComponent("Configuration/\(name)"))
    return try #require(PropertyListSerialization.propertyList(from: data, format: nil) as? [String: Any])
}

@Test func secondInstanceLockIsRefusedUntilTheFirstIsReleased() throws {
    let url = FileManager.default.temporaryDirectory.appendingPathComponent("keyloom-lock-\(UUID().uuidString)/agent.lock")
    var first = InstanceLock.acquire(at: url)
    #expect(first != nil)
    #expect(InstanceLock.acquire(at: url) == nil) // flock is per open file description, so this conflicts in-process
    first = nil                                    // released on close, as on process exit or crash
    #expect(InstanceLock.acquire(at: url) != nil)
    let mode = try FileManager.default.attributesOfItem(atPath: url.path)[.posixPermissions] as? Int
    #expect(mode == 0o600)
}

@Test func launchAgentRestartsOnlyAfterCrashes() throws {
    let p = try plist("com.keyloom.agent.plist")
    #expect(p["Label"] as? String == "com.keyloom.agent")
    #expect(p["BundleProgram"] as? String == "Contents/Library/LoginItems/KeyloomAgent.app/Contents/MacOS/KeyloomAgent")
    #expect(p["AssociatedBundleIdentifiers"] as? [String] == ["com.keyloom.app"])
    // Exit 0 (stop, duplicate instance) and exit 77 (permission missing) must not be restarted: no restart loops.
    #expect((p["KeepAlive"] as? [String: Bool]) == ["Crashed": true])
    #expect(p["RunAtLoad"] as? Bool == false)                       // on demand: login start is a separate, optional job
    #expect((p["EnvironmentVariables"] as? [String: String]) == ["KEYLOOM_LAUNCHD_JOB": "1"]) // documented key, not XPC_SERVICE_NAME
    #expect(p["ProcessType"] as? String == "Interactive")
    #expect(p["Program"] == nil && p["ProgramArguments"] == nil) // SMAppService resolves BundleProgram
    #expect(p["StartInterval"] == nil && p["WatchPaths"] == nil)  // no periodic or file-watching launches
    #expect((p["MachServices"] as? [String: Bool]) == ["com.keyloom.agent.xpc": true]) // app ↔ agent XPC only
}

@Test func loginStarterRunsOnceAndOnlyStartsTheAgent() throws {
    let p = try plist("com.keyloom.agent.login.plist")
    #expect(p["Label"] as? String == "com.keyloom.agent.login")
    #expect(p["BundleProgram"] as? String == "Contents/MacOS/keyloom")
    #expect((p["EnvironmentVariables"] as? [String: String]) == ["KEYLOOM_LOGIN_START": "1"])
    #expect(p["RunAtLoad"] as? Bool == true && p["KeepAlive"] == nil)  // once per login, never kept alive
    #expect(p["MachServices"] == nil && p["ProgramArguments"] == nil)
}

@Test func appBundleConfigurationIsConsistent() throws {
    let app = try plist("Keyloom-Info.plist")
    let agent = try plist("KeyloomAgent-Info.plist")
    #expect(app["CFBundleIdentifier"] as? String == "com.keyloom.app")
    #expect(app["CFBundleExecutable"] as? String == "KeyloomApp") // must match the SwiftPM product name
    #expect(agent["CFBundleIdentifier"] as? String == "com.keyloom.agent") // TCC identity: never change
    let bundleScript = try String(contentsOf: repo.appendingPathComponent("Scripts/bundle-app.sh"), encoding: .utf8)
    #expect(bundleScript.contains("Contents/Library/LoginItems/KeyloomAgent.app"))
    #expect(bundleScript.contains("com.keyloom.agent.login.plist"))
}
