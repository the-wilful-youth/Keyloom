// swift-tools-version:5.10
import PackageDescription

// SwiftPM only. App bundle, SMAppService and entitlements arrive with Xcode targets (see ARCHITECTURE.md roadmap).
let package = Package(
    name: "Keyloom",
    platforms: [.macOS(.v14)],
    targets: [
        // Pure logic, no system frameworks beyond Foundation: unit-testable and shared by agent, app and CLI.
        .target(name: "KeyloomCore"),
        // SQLite through the system library; no third-party wrapper.
        .target(name: "KeyloomStorage", dependencies: ["KeyloomCore"], linkerSettings: [.linkedLibrary("sqlite3")]),
        .executableTarget(name: "KeyloomAgent", dependencies: ["KeyloomCore", "KeyloomStorage"]),
        .executableTarget(name: "keyloom", dependencies: ["KeyloomCore", "KeyloomStorage"], path: "Sources/KeyloomCLI"),
        // Black-box harness driving a running agent (not shipped).
        .executableTarget(name: "KeyloomBench", path: "Benchmarks/KeyloomBench"),
        .testTarget(name: "KeyloomCoreTests", dependencies: ["KeyloomCore"]),
        .testTarget(name: "KeyloomStorageTests", dependencies: ["KeyloomCore", "KeyloomStorage"]),
    ]
)
