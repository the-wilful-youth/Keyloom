// swift-tools-version:6.4
import PackageDescription

// SwiftPM only; Scripts/bundle-app.sh assembles Keyloom.app (app shell + embedded KeyloomAgent.app + CLI + LaunchAgent plist).
let package = Package(
    name: "Keyloom",
    platforms: [.macOS(.v14)],
    targets: [
        // Pure logic, no system frameworks beyond Foundation: unit-testable and shared by agent, app and CLI.
        .target(name: "KeyloomCore"),
        // Template language: parser, validation, evaluation (docs/user-guide/templates.md). Pure Swift, no runtime eval.
        .target(name: "KeyloomTemplates", dependencies: ["KeyloomCore"]),
        // SQLite through the system library; no third-party wrapper.
        // C shim for SQLite calls Swift can't make (variadic sqlite3_db_config); system SQLite only, no third-party code.
        .target(name: "CKeyloomSQLite", linkerSettings: [.linkedLibrary("sqlite3")]),
        .target(name: "KeyloomStorage", dependencies: ["KeyloomCore", "KeyloomTemplates", "CKeyloomSQLite"], linkerSettings: [.linkedLibrary("sqlite3")]),
        // Optional, transport-independent, end-to-end encrypted sync (CryptoKit). Never linked by the agent.
        .target(name: "KeyloomSync", dependencies: ["KeyloomCore", "KeyloomStorage"]),
        // Sign-in sync transports (Google Drive, Microsoft OneDrive) and their OAuth. Only the app links it: the agent
        // and the CLI stay free of network code. Providers only ever receive KeyloomSync's encrypted files.
        .target(name: "KeyloomCloud", dependencies: ["KeyloomSync"]),
        // Import adapters (CSV/TSV, Espanso, macOS text replacements, Text Blaze where documented). Pure parsing, no execution.
        .target(name: "KeyloomMigration", dependencies: ["KeyloomCore", "KeyloomTemplates"]),
        // Signed update manifests (Ed25519, CryptoKit): parsing, verification, version comparison. No networking here.
        .target(name: "KeyloomUpdate"),
        // Login item (SMAppService) and launchd control, for the app and the CLI. The agent never links it.
        .target(name: "KeyloomService", linkerSettings: [.linkedFramework("ServiceManagement")]),
        // Typed app ↔ agent XPC protocol and code-signature helpers (Foundation + Security only).
        .target(name: "KeyloomIPC"),
        .executableTarget(name: "KeyloomAgent", dependencies: ["KeyloomCore", "KeyloomStorage", "KeyloomIPC", "KeyloomTemplates"]),
        .executableTarget(name: "keyloom", dependencies: ["KeyloomCore", "KeyloomStorage", "KeyloomService", "KeyloomTemplates",
                                                          "KeyloomMigration", "KeyloomSync"], path: "Sources/KeyloomCLI"),
        // Keyloom.app executable (KeyloomApp, not "Keyloom": it would collide with "keyloom" on a case-insensitive disk).
        // Non-UI app state and logic (agent monitor, library, editor, previews): importable, so it is unit-tested.
        .target(name: "KeyloomAppModel", dependencies: ["KeyloomCore", "KeyloomStorage", "KeyloomService", "KeyloomIPC", "KeyloomTemplates",
                                                        "KeyloomSync", "KeyloomCloud", "KeyloomMigration", "KeyloomUpdate"]),
        // SwiftUI views and AppKit glue only.
        .executableTarget(name: "KeyloomApp", dependencies: ["KeyloomAppModel", "KeyloomCloud", "KeyloomCore", "KeyloomStorage", "KeyloomService",
                                                             "KeyloomTemplates", "KeyloomMigration", "KeyloomUpdate", "KeyloomIPC"],
                          path: "Sources/KeyloomApp"),
        // Black-box harness driving a running agent (not shipped).
        .executableTarget(name: "KeyloomBench", path: "Benchmarks/KeyloomBench", swiftSettings: [.defaultIsolation(MainActor.self)]),
        // Application-compatibility harness: drives real apps against a running agent on an isolated test database (not shipped).
        .executableTarget(name: "KeyloomCompat", dependencies: ["KeyloomCore", "KeyloomStorage"], path: "Tools/KeyloomCompat",
                          swiftSettings: [.defaultIsolation(MainActor.self)]),
        .testTarget(name: "KeyloomAppTests", dependencies: ["KeyloomApp", "KeyloomAppModel", "KeyloomCore", "KeyloomService"]),
        .testTarget(name: "KeyloomCoreTests", dependencies: ["KeyloomCore"]),
        .testTarget(name: "KeyloomTemplatesTests", dependencies: ["KeyloomTemplates", "KeyloomCore"]),
        .testTarget(name: "KeyloomAppModelTests", dependencies: ["KeyloomAppModel", "KeyloomCloud", "KeyloomCore", "KeyloomStorage", "KeyloomTemplates",
                                                              "KeyloomIPC", "KeyloomSync", "KeyloomService"]),
        .testTarget(name: "KeyloomStorageTests", dependencies: ["KeyloomCore", "KeyloomStorage"]),
        .testTarget(name: "KeyloomSyncTests", dependencies: ["KeyloomSync", "KeyloomCore", "KeyloomStorage"]),
        .testTarget(name: "KeyloomCloudTests", dependencies: ["KeyloomCloud", "KeyloomSync"]),
        .testTarget(name: "KeyloomUpdateTests", dependencies: ["KeyloomUpdate"]),
        .testTarget(name: "KeyloomIPCTests", dependencies: ["KeyloomIPC", "KeyloomTemplates", "KeyloomCore"]),
        .testTarget(name: "KeyloomMigrationTests", dependencies: ["KeyloomMigration", "KeyloomCore", "KeyloomTemplates"]),
    ]
)
