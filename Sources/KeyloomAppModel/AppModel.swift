import Foundation
import KeyloomCore
import KeyloomService
import ServiceManagement

/// App-wide state that outlives windows: settings, agent status, and actions handed from the menu bar or menu
/// commands to the main window (which may not be open yet).
@MainActor @Observable
public final class AppModel {
    public static let shared = AppModel()

    public enum PendingAction: Equatable, Sendable { case newSnippet, search }

    public let settings: AppSettings
    public let agent: AgentMonitor
    public var pendingAction: PendingAction?
    /// Set by the main window while its editor has unsaved changes (checked on quit).
    public var hasUnsavedChanges = false
    /// An unsaved draft kept in memory when the main window closes, restored when it reopens. Never written to disk.
    public var stashedDraft: EditorModel?
    /// Quitting would lose edits: in the open editor, or a draft stashed when the window closed (memory only).
    public var needsQuitConfirmation: Bool { hasUnsavedChanges || stashedDraft?.isDirty == true }

    /// Interactive forms requested by the agent (IPC v2).
    public let forms: FormCoordinator
    /// "Check for Updates…" (menu and Settings → About share one state). Network only on click.
    public let updates = UpdateChecker()

    /// Optional end-to-end encrypted folder sync, run by the app only while it is running.
    public let sync: SyncCoordinator

    public init(settings: AppSettings? = nil, agent: AgentMonitor? = nil, observeForms: Bool = true, sync: SyncCoordinator? = nil) {
        self.settings = settings ?? AppSettings()
        let agent = agent ?? AgentMonitor()
        self.agent = agent
        let forms = FormCoordinator(transport: { [weak agent] in agent?.formTransport }, observe: observeForms)
        self.forms = forms
        self.sync = sync ?? SyncCoordinator()
        agent.onBecameRunning = { [weak forms] in Task { await forms?.checkPending() } }
    }

    /// "Delete All Local Data" after the user confirmed: stops sync (optionally forgetting its key), unregisters the
    /// login items (optional) or just stops the agent, then removes the support folder. Returns problems, if any.
    public func deleteAllLocalData(removeSyncKey: Bool, removeLoginItems: Bool, directory: URL = LocalData.supportDirectory) -> [String] {
        var problems: [String] = []
        do { try sync.disable(forgetKey: removeSyncKey) } catch { problems.append("Sync key: \(UserMessage.text(for: error))") }
        if removeLoginItems, AgentService.isInsideAppBundle {
            do { try AgentService.uninstall() } catch { problems.append("Login items: \(error.localizedDescription)") } // launchd stops the agent
            settings.refreshOpenAtLogin()
            if settings.openAtLogin {
                do { try settings.setOpenAtLogin(false) } catch { problems.append("Open at login: \(error.localizedDescription)") }
            }
            agent.refreshRegistration()
        }
        // Synchronous (bounded by launchctl's 5 s timeout): the agent must be gone before its folder is erased.
        if AgentService.isInsideAppBundle, AgentService.isLoaded {
            AgentService.stop() // returns once SIGTERM is sent: wait (bounded, ≤ 5 s) until the agent has exited
            let deadline = Date().addingTimeInterval(5)
            while AgentService.isRunning, Date() < deadline { Thread.sleep(forTimeInterval: 0.1) }
        } else if agent.isRunning { AgentService.stop() }
        do { try LocalData.erase(directory: directory) } catch { problems.append(UserMessage.text(for: error)) }
        return problems
    }
}

/// User preferences (UserDefaults). Only app-side preferences live here; snippet data lives in the database.
@MainActor @Observable
public final class AppSettings {
    @ObservationIgnored private let defaults: UserDefaults

    /// Menu bar icon. When shown, closing the window keeps Keyloom in the menu bar; otherwise closing quits the app.
    public var showMenuBarIcon: Bool { didSet { defaults.set(showMenuBarIcon, forKey: "showMenuBarIcon") } }
    public var onboardingCompleted: Bool { didSet { defaults.set(onboardingCompleted, forKey: "onboardingCompleted") } }
    public var defaultTrigger: Trigger { didSet { defaults.set(defaultTrigger.rawValue, forKey: "defaultTrigger") } }
    /// Mirrors SMAppService.mainApp (the menu bar app at login; independent of the agent).
    public private(set) var openAtLogin = false

    public init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        defaults.register(defaults: ["showMenuBarIcon": true])
        showMenuBarIcon = defaults.bool(forKey: "showMenuBarIcon")
        onboardingCompleted = defaults.bool(forKey: "onboardingCompleted")
        defaultTrigger = Trigger(rawValue: defaults.string(forKey: "defaultTrigger") ?? "") ?? .immediate
    }

    public func refreshOpenAtLogin() { openAtLogin = SMAppService.mainApp.status == .enabled }

    public func setOpenAtLogin(_ on: Bool) throws {
        if on { try SMAppService.mainApp.register() } else { try SMAppService.mainApp.unregister() }
        refreshOpenAtLogin()
    }
}
