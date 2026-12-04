// swift-tools-version:5.10
import PackageDescription

// Phase 0: SwiftPM only. App bundle, SMAppService and entitlements arrive with Xcode targets (see ARCHITECTURE.md, Phase 1).
let package = Package(
    name: "Keyloom",
    platforms: [.macOS(.v14)],
    targets: [
        // Pure logic, no system frameworks beyond Foundation: unit-testable and shared by agent, app and CLI.
        .target(name: "KeyloomCore"),
        .executableTarget(name: "KeyloomAgent", dependencies: ["KeyloomCore"]),
        // Black-box harness driving a running agent (not shipped).
        .executableTarget(name: "KeyloomBench", path: "Benchmarks/KeyloomBench"),
        .testTarget(name: "KeyloomCoreTests", dependencies: ["KeyloomCore"]),
    ]
)
