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
        Self.disableTextSubstitution(in: .standard) // before any window creates a field editor
        _model = State(initialValue: AppModel.shared)
    }

    /// SwiftUI text fields (shortcut, name, variables, form inputs) edit through the window's field editor, which takes
    /// its smart quotes, dashes, text replacement and autocorrect from the user's global setting: `--sig` would be saved
    /// as `—sig` and never fire. There is no per-field SwiftUI switch for these, so they are turned off in the app's own
    /// domain, which outranks NSGlobalDomain (register(defaults:) would not: the registration domain ranks below it).
    static func disableTextSubstitution(in defaults: UserDefaults) {
        for key in textSubstitutionKeys { defaults.set(false, forKey: key) }
    }

    static let textSubstitutionKeys = ["NSAutomaticQuoteSubstitutionEnabled", "NSAutomaticDashSubstitutionEnabled",
                                       "NSAutomaticTextReplacementEnabled", "NSAutomaticSpellingCorrectionEnabled",
                                       "NSAutomaticCapitalizationEnabled", "NSAutomaticPeriodSubstitutionEnabled"]

    var body: some Scene {
        Window("Keyloom", id: WindowID.main) {
            MainWindow()
                .environment(model)
                .frame(minWidth: 760, minHeight: 480)
        }
        .defaultSize(width: 1120, height: 740)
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

extension KeyboardShortcut {
    static let newSnippet = KeyboardShortcut("n")
    static let newFolder = KeyboardShortcut("n", modifiers: [.command, .shift])
    static let save = KeyboardShortcut("s")
    static let toggleInspector = KeyboardShortcut("i", modifiers: [.command, .option])
    static let find = KeyboardShortcut("f")
}

struct KeyloomCommands: Commands {
    let model: AppModel
    @FocusedValue(\.snippetCommands) private var snippet
    @Environment(\.openWindow) private var openWindow
    @AppStorage("library.sort") private var sort = SnippetSort.shortcutAscending // same key as MainWindow

    var body: some Commands {
        CommandGroup(replacing: .newItem) {
            Button("New Snippet") {
                if let snippet { snippet.newSnippet() } else { model.pendingAction = .newSnippet; openWindow(id: WindowID.main) }
            }
            .keyboardShortcut(.newSnippet)
        }
        CommandGroup(after: .newItem) {
            Button("New Folder…") { snippet?.newFolder() }
                .keyboardShortcut(.newFolder)
                .disabled(snippet == nil)
            // HIG toolbars › every toolbar item is also a menu bar command.
            Button("Add from Examples…") { snippet?.addFromExamples() }
                .disabled(snippet == nil)
        }
        CommandGroup(before: .saveItem) {
            // The same dialogs as Settings → Data & Backups, where export also offers a folder, chosen snippets or CSV.
            Button("Import Snippets…") { ArchiveTransfer.runImport(format: nil) }
                .disabled(model.dataOperation != nil)
            Button("Export All Snippets…") { ArchiveTransfer.runExport(scope: .all, format: .json, variables: [], counters: false) }
                .disabled(model.dataOperation != nil)
            Divider()
            Button("Back Up Now…") { ArchiveTransfer.runBackup(includeSensitive: false) }
                .disabled(model.dataOperation != nil)
            Button("Restore from Backup…") { ArchiveTransfer.runRestore(model: model) }
                .disabled(model.dataOperation != nil)
            Divider()
        }
        CommandGroup(replacing: .printItem) {
            Button("Print Shortcut List…") { ArchiveTransfer.printShortcutList() }
                .keyboardShortcut("p")
                .disabled(model.isReplacingLocalData)
        }
        CommandGroup(after: .sidebar) {
            Picker("Sort Snippets By", selection: $sort) {
                ForEach(SnippetSort.allCases, id: \.self) { Text($0.title).tag($0) }
            }
            Button(snippet?.inspectorVisible == true ? "Hide Inspector" : "Show Inspector") {
                snippet?.toggleInspector?()
            }
            .keyboardShortcut(.toggleInspector)
            .disabled(snippet?.toggleInspector == nil)
        }
        CommandMenu("Snippet") {
            Button("Save") { snippet?.save?() }
                .keyboardShortcut(.save)
                .disabled(snippet?.save == nil)
            Button("Duplicate") { snippet?.duplicate?() }
                .keyboardShortcut("d")
                .disabled(snippet?.duplicate == nil)
            Button(snippet?.snippetEnabled == true ? "Disable Snippet" : "Enable Snippet") { snippet?.toggleEnabled?() }
                .keyboardShortcut("e", modifiers: [.command, .shift])
                .disabled(snippet?.toggleEnabled == nil)
            Divider()
            // No key equivalent: ⌘⌫ must stay "delete to line start" in text fields. The list handles Delete itself.
            Button("Delete…") { snippet?.delete?() }
                .disabled(snippet?.delete == nil)
        }
        CommandGroup(replacing: .appInfo) {
            // The stock panel shows only CFBundleShortVersionString; this shows the prerelease version (W18).
            Button("About Keyloom") {
                NSApp.orderFrontStandardAboutPanel(options: [
                    .applicationVersion: UpdateChecker.bundleVersion(),
                    .version: Bundle.main.object(forInfoDictionaryKey: "CFBundleVersion") as? String ?? "",
                ])
                NSApp.activate()
            }
        }
        CommandGroup(after: .appInfo) {
            Button(UpdateFlow.actionTitle(model.updates.state)) { Task { await UpdateFlow.run(model.updates) } }
                .disabled(!UpdateFlow.actionEnabled(model.updates.state))
        }
        CommandGroup(replacing: .help) {
            Button("What's New in Keyloom") { WhatsNewWindow.showForRunningVersion() }
            Button("Keyloom Releases") { NSWorkspace.shared.open(UpdateChecker.releasesPage) }
        }
        CommandGroup(after: .textEditing) {
            Button("Find Snippets") {
                if let snippet { snippet.find() } else { model.pendingAction = .search; openWindow(id: WindowID.main) }
            }
            .keyboardShortcut(.find)
        }
    }
}

final class AppDelegate: NSObject, NSApplicationDelegate {
    private var launchedAsLoginItem = false

    @MainActor
    func applicationWillFinishLaunching(_ notification: Notification) {
        AppModel.shared.settings.appearance.apply(to: NSApplication.shared)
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
        AppModel.shared.startAutoBackups()
        startAutomaticUpdateChecks()
        let version = UpdateChecker.bundleVersion()
        if let entry = WhatsNew.pending(current: version) {
            if !launchedAsLoginItem { // a login-item launch stays quiet; shown the next time the app is opened
                WhatsNewWindow.show(entry)
                WhatsNew.markSeen(current: version)
            }
        } else {
            WhatsNew.markSeen(current: version)
        }
        if launchedAsLoginItem {
            DispatchQueue.main.async {
                for window in NSApp.windows where window.identifier?.rawValue.hasPrefix(WindowID.main) == true { window.close() }
                NSApp.setActivationPolicy(.accessory)
            }
        }
    }

    /// Hourly ticks; UpdateChecker.checkIfDue lets one check a day through (and none when turned off in Settings).
    /// The first tick waits a minute so launch and login stay quiet.
    @MainActor
    private func startAutomaticUpdateChecks() {
        let tick: @Sendable () -> Task<Void, Never> = { Task { @MainActor in await UpdateFlow.runAutomatically(AppModel.shared.updates) } }
        DispatchQueue.main.asyncAfter(deadline: .now() + 60) { _ = tick() }
        Timer.scheduledTimer(withTimeInterval: 3600, repeats: true) { _ in _ = tick() }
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
        .accessibilityLabel("Keyloom: \(MenuBarContent.statusLine(agent.status))")
    }
}
