// Keyloom.app — Phase 2 shell. Launching it enables the agent at login and makes sure it is running; Phase 3
// replaces this executable with the SwiftUI app (same bundle, same login-item plumbing).
//   Keyloom.app/Contents/MacOS/KeyloomApp --status | --disable   (from Terminal)
import Foundation
import KeyloomService

func say(_ s: String) { fputs("Keyloom: \(s)\n", stderr) }

let args = CommandLine.arguments
guard AgentService.isInsideAppBundle else {
    say("run this from Keyloom.app (Scripts/bundle-app.sh); login items need the app bundle.")
    exit(1)
}

if args.contains("--status") {
    say("agent \(AgentService.describe(AgentService.status)); launchd job \(AgentService.isLoaded ? "loaded" : "not loaded")")
    exit(0)
}

if args.contains("--disable") {
    do { try AgentService.disable(); say("agent disabled at login and stopped") } catch { say("disable failed: \(error)"); exit(1) }
    exit(0)
}

do {
    try AgentService.enable()
} catch {
    say("enable failed: \(error)")
}
switch AgentService.status {
case .enabled:
    // Already enabled but possibly not running (exit 77 before a grant isn't restarted): start it if needed.
    AgentService.start()
    say("agent enabled at login and running")
case .requiresApproval:
    say("approve Keyloom in System Settings → General → Login Items")
    AgentService.openLoginItemsSettings()
case let s:
    say("agent \(AgentService.describe(s))")
    exit(1)
}
