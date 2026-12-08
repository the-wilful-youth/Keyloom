import AppKit
import KeyloomAppModel
import SwiftUI

/// Menu-style MenuBarExtra: built when opened, from AgentMonitor's event-driven state. No status polling.
struct MenuBarContent: View {
    @Environment(AppModel.self) private var model
    @Environment(\.openWindow) private var openWindow
    @Environment(\.openSettings) private var openSettings

    var body: some View {
        let agent = model.agent
        Text(agent.summary)
        if agent.isRunning, agent.status.secureInputActive {
            // Secure Input (a password field, or an app that turns it on) hides typing from the agent.
            Text("Not expanding while Secure Input is on")
        }
        if agent.isRunning, agent.status.multilineBlocked {
            // TerminalSafety: in a terminal every line break would act as Return and run the line as a command.
            Text("A multi-line snippet wasn't typed into a terminal")
            Text("Each line could run as a command. Copy it from Keyloom and paste it instead.")
        }
        if agent.isRunning {
            Button(agent.isPaused ? "Resume Expansion" : "Pause Expansion") {
                Task { await agent.setPaused(!agent.isPaused) }
            }
            .disabled(!agent.canControl)
        } else {
            Button("Start Expansion Agent") { agent.start() }
        }
        if agent.isRunning {
            Button("Stop Expansion Agent…") { AgentStopConfirmation.run(agent) }
        }
        Divider()
        Button("New Snippet") { model.pendingAction = .newSnippet; showMain() }
        Button("Search Snippets…") { model.pendingAction = .search; showMain() }
        Button("Open Keyloom") { showMain() }
        Divider()
        Button("Settings…") { NSApp.activate(); openSettings() }
            .keyboardShortcut(",")
        Button("Check for Updates…") { Task { await UpdateFlow.run(model.updates) } }
            .disabled(model.updates.state != .idle)
        Divider()
        Button("Quit Keyloom") { NSApp.terminate(nil) }
            .keyboardShortcut("q")
        if let footnote = Self.quitFootnote(agentRunning: agent.isRunning) { Text(footnote) }
    }

    /// Only true while the agent runs: quitting the app never stops it, but there's nothing to keep running otherwise.
    static func quitFootnote(agentRunning: Bool) -> String? {
        agentRunning ? "Expansion keeps running after quitting" : nil
    }

    private func showMain() {
        openWindow(id: WindowID.main)
        NSApp.activate()
    }
}

/// The one Stop-agent confirmation, shared by the menu bar, Settings and the workspace.
@MainActor
enum AgentStopConfirmation {
    static func run(_ agent: AgentMonitor) {
        let alert = NSAlert()
        alert.messageText = "Stop the expansion agent?"
        alert.informativeText = "Shortcuts won't expand until you start it again from Keyloom (or at the next login, if it starts at login). Quitting Keyloom, by contrast, leaves expansion running."
        alert.addButton(withTitle: "Stop Agent")
        alert.addButton(withTitle: "Cancel")
        NSApp.activate()
        if alert.runModal() == .alertFirstButtonReturn { agent.stop() }
    }
}
