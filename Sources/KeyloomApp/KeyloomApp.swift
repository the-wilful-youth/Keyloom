import AppKit
import KeyloomAppModel
import KeyloomCore
import KeyloomStorage
import SwiftUI

@main
struct KeyloomApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var appDelegate
    @State private var model: AppModel

    init() {
        TestIsolation.enforce("Keyloom") // before the model opens a database (fail closed)
        _model = State(initialValue: AppModel.shared)
    }

    var body: some Scene {
        Window("Keyloom", id: WindowID.main) {
            MainWindow()
                .environment(model)
                .frame(minWidth: 760, minHeight: 440)
        }
        .defaultSize(width: 980, height: 620)
        .commands { KeyloomCommands(model: model) }

        Window("Welcome to Keyloom", id: WindowID.onboarding) {
            OnboardingView()
                .environment(model)
        }
        .windowResizability(.contentSize)
        .defaultPosition(.center)

        Settings {
            SettingsView()
                .environment(model)
        }

        MenuBarExtra(isInserted: Binding(get: { model.settings.showMenuBarIcon },
                                         set: { model.settings.showMenuBarIcon = $0 })) {
            MenuBarContent()
                .environment(model)
        } label: {
            MenuBarIcon(agent: model.agent)
        }
        .menuBarExtraStyle(.menu)
    }
}

struct KeyloomCommands: Commands {
    let model: AppModel
    @FocusedValue(\.snippetCommands) private var snippet
    @Environment(\.openWindow) private var openWindow

    var body: some Commands {
        CommandGroup(replacing: .newItem) {
            Button("New Snippet") {
                if let snippet { snippet.newSnippet() } else { model.pendingAction = .newSnippet; openWindow(id: WindowID.main) }
            }
            .keyboardShortcut("n")
        }
        CommandGroup(after: .newItem) {
            Button("New Folder…") { snippet?.newFolder() }
                .keyboardShortcut("n", modifiers: [.command, .shift])
                .disabled(snippet == nil)
        }
        CommandMenu("Snippet") {
            Button("Save") { snippet?.save?() }
                .keyboardShortcut("s")
                .disabled(snippet?.save == nil)
            Button("Duplicate") { snippet?.duplicate?() }
                .keyboardShortcut("d")
                .disabled(snippet?.duplicate == nil)
            Button("Enable / Disable") { snippet?.toggleEnabled?() }
                .keyboardShortcut("e", modifiers: [.command, .shift])
                .disabled(snippet?.toggleEnabled == nil)
            Divider()
            // No key equivalent: ⌘⌫ must stay "delete to line start" in text fields. The list handles Delete itself.
            Button("Delete…") { snippet?.delete?() }
                .disabled(snippet?.delete == nil)
        }
        CommandGroup(after: .appInfo) {
            Button("Check for Updates…") { Task { await UpdateFlow.run(model.updates) } }
                .disabled(model.updates.state != .idle)
        }
        CommandGroup(after: .textEditing) {
            Button("Find Snippets") {
                if let snippet { snippet.find() } else { model.pendingAction = .search; openWindow(id: WindowID.main) }
            }
            .keyboardShortcut("f")
        }
    }
}

final class AppDelegate: NSObject, NSApplicationDelegate {
    private var launchedAsLoginItem = false

    func applicationWillFinishLaunching(_ notification: Notification) {
        // Opened by "Open Keyloom at login": start in the menu bar only, without the main window.
        let event = NSAppleEventManager.shared().currentAppleEvent
        launchedAsLoginItem = event?.eventID == kAEOpenApplication
            && event?.paramDescriptor(forKeyword: keyAEPropData)?.enumCodeValue == keyAELaunchedAsLogInItem
    }

    @MainActor
    func applicationDidFinishLaunching(_ notification: Notification) {
        // Interactive forms: shown when the agent posts its notification, and once now (it may have launched us for one).
        let forms = AppModel.shared.forms
        forms.onPresent = { FormPanelController.shared.present($0) }
        Task { await forms.checkPending() }
        AppModel.shared.sync.activate() // watches the sync folder only while the app runs
        if launchedAsLoginItem {
            DispatchQueue.main.async {
                for window in NSApp.windows where window.identifier?.rawValue.hasPrefix(WindowID.main) == true { window.close() }
                NSApp.setActivationPolicy(.accessory)
            }
        }
    }

    @MainActor
    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        !AppModel.shared.settings.showMenuBarIcon
    }

    @MainActor
    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        guard AppModel.shared.needsQuitConfirmation else { return .terminateNow }
        let alert = NSAlert()
        alert.messageText = "Quit with unsaved changes?"
        alert.informativeText = AppModel.shared.hasUnsavedChanges ? "The snippet you're editing hasn't been saved."
            : "A snippet you were editing when you closed the window hasn't been saved. Open Keyloom to save it."
        alert.addButton(withTitle: "Cancel")
        alert.addButton(withTitle: "Quit Anyway")
        return alert.runModal() == .alertSecondButtonReturn ? .terminateNow : .terminateCancel
    }
}

/// The bundled template icon while expansion is active; an SF Symbol shows paused / not running (and is the fallback
/// when the icon isn't bundled, e.g. `swift run`).
struct MenuBarIcon: View {
    let agent: AgentMonitor

    var body: some View {
        Group {
            if agent.isRunning, !agent.isPaused, let icon = NSImage(named: "MenuBarIconTemplate") {
                Image(nsImage: icon)
            } else {
                Image(systemName: agent.menuBarSymbol)
            }
        }
        .accessibilityLabel("Keyloom: \(agent.summary)")
    }
}
