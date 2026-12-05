// swift-tools-version:5.10
import PackageDescription

// SwiftPM only; Scripts/bundle-app.sh assembles Keyloom.app (app shell + embedded KeyloomAgent.app + CLI + LaunchAgent plist).
let package = Package(
    name: "Keyloom",
    platforms: [.macOS(.v14)],
    targets: [
        // Pure logic, no system frameworks beyond Foundation: unit-testable and shared by agent, app and CLI.
        .target(name: "KeyloomCore"),
        // SQLite through the system library; no third-party wrapper.
        .target(name: "KeyloomStorage", dependencies: ["KeyloomCore"], linkerSettings: [.linkedLibrary("sqlite3")]),
        // Login item (SMAppService) and launchd control, for the app and the CLI. The agent never links it.
        .target(name: "KeyloomService", linkerSettings: [.linkedFramework("ServiceManagement")]),
        // Typed app ↔ agent XPC protocol and code-signature helpers (Foundation + Security only).
        .target(name: "KeyloomIPC"),
        .executableTarget(name: "KeyloomAgent", dependencies: ["KeyloomCore", "KeyloomStorage", "KeyloomIPC"]),
        .executableTarget(name: "keyloom", dependencies: ["KeyloomCore", "KeyloomStorage", "KeyloomService"], path: "Sources/KeyloomCLI"),
        // Keyloom.app executable (KeyloomApp, not "Keyloom": it would collide with "keyloom" on a case-insensitive disk).
        .executableTarget(name: "KeyloomApp", dependencies: ["KeyloomCore", "KeyloomStorage", "KeyloomService", "KeyloomIPC"],
                          path: "Sources/KeyloomApp"),
        // Black-box harness driving a running agent (not shipped).
        .executableTarget(name: "KeyloomBench", path: "Benchmarks/KeyloomBench"),
        .testTarget(name: "KeyloomCoreTests", dependencies: ["KeyloomCore"]),
        .testTarget(name: "KeyloomStorageTests", dependencies: ["KeyloomCore", "KeyloomStorage"]),
    ]
)
