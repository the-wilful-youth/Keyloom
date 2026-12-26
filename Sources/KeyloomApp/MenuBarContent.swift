import AppKit
import KeyloomAppModel
import KeyloomCore
import SwiftUI

/// Menu-style MenuBarExtra: built when opened, from AgentMonitor's event-driven state. No status polling.
struct MenuBarContent: View {
    @Environment(AppModel.self) private var model
    @Environment(\.openWindow) private var openWindow
    @Environment(\.openSettings) private var openSettings

    var body: some View {
        let agent = model.agent
        Text(Self.statusLine(agent.status))
        if agent.isRunning, agent.status.multilineBlocked {
            // TerminalSafety: in a terminal a line break acts as Return, and other control characters as shell commands.
            Text("A snippet with line breaks or control characters wasn't typed into a terminal")
            Text("The terminal could run it as a command. Copy it from Keyloom and paste it instead.")
        }
        if agent.isRunning {
            Button(agent.isPaused ? "Resume Expansion" : "Pause Expansion") {
                Task { await agent.setPaused(!agent.isPaused) }
            }
            .disabled(!agent.canControl)
        } else {
            Button("Start Expansion Agent") { agent.start() }
                .disabled(model.isReplacingLocalData)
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
        Button(UpdateFlow.actionTitle(model.updates.state)) { Task { await UpdateFlow.run(model.updates) } }
            .disabled(!UpdateFlow.actionEnabled(model.updates.state))
        Divider()
        Button("Quit Keyloom") { NSApp.terminate(nil) }
            .keyboardShortcut("q")
        if let footnote = Self.quitFootnote(agentRunning: agent.isRunning) { Text(footnote) }
    }

    static func statusLine(_ status: AgentStatus) -> String {
        if status.secureInputActive && !status.crashLoop && !status.paused && AgentMonitor.getStartedEnabled(status) {
            return "Expansion unavailable while Secure Input is on"
        }
        return AgentMonitor.summary(for: status)
    }

    /// The agent can keep running with expansion paused or blocked.
    static func quitFootnote(agentRunning: Bool) -> String? {
        agentRunning ? "The expansion agent stays running after quitting" : nil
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
        alert.informativeText = "Shortcuts won't expand until you start the agent again from Keyloom (or at the next login, if it starts at login). The agent stays running when you quit Keyloom."
        alert.addButton(withTitle: "Cancel")
        alert.addButton(withTitle: "Stop Agent")
        NSApp.activate()
        if alert.runModal() == .alertSecondButtonReturn { agent.stop() }
    }
}
